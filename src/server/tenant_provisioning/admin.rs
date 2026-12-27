//! design-tenant-provisioning EPIC-002: administrator onboarding and the
//! observable operation surface over the EPIC-001 contract.
//!
//! ITEM-004: administrator-only REST intents (create, readers, migration,
//! retirement), a redacted status view and generation-bound actions. Each
//! action is idempotent per `(principal, idempotency key)`: the request is
//! persisted create-only before it is applied, and a replay returns the
//! stored result. Transitions whose handlers belong to later epics are
//! refused before anything is persisted. `create` writes the tenant's
//! metadata under the operation's persisted ID. An opted-in server also
//! publishes the encrypted installer's seed. Neither step routes the tenant
//! or dispatches an ARM action.
//!
//! ITEM-005: `vlite-server tenant-deployment`, the same contracts from the
//! command line. Requests are read from files, never from arguments.
//!
//! The legacy `POST /v1/admin/tenants` is unchanged (OD-001).
use super::drv_request;
use super::transfer;
use super::*;
use crate::server::admin::Role;
use crate::server::failover::operations::phase_two::lifecycle::{ControlSlots, Stage};
use crate::server::gateway_mode::ControlStateLock;
use crate::server::{audit, cloud_recovery, credentials, tenants, users};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Mutex, Weak};

mod application_key;
mod bootstrap_writer;
mod dedicated;

type SeedLocks = Mutex<BTreeMap<String, Weak<Mutex<()>>>>;
const PENDING_BATCH: usize = 8;
const PENDING_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

// Owned by the poll loop, not by Deployments. Joining the poller on
// shutdown also waits for every renewal still using the admin directory.
#[derive(Default)]
struct PendingTasks(Vec<(String, std::thread::JoinHandle<()>)>);

impl PendingTasks {
    fn join(&mut self, all: bool) {
        for (_, task) in self.0.extract_if(.., |(_, task)| all || task.is_finished()) {
            if task.join().is_err() {
                Deployments::log_refresh_failure(&crate::server::internal("renewal thread failed"));
            }
        }
    }
}

impl Drop for PendingTasks {
    fn drop(&mut self) {
        self.join(true);
    }
}

pub(super) struct ApprovedInstaller {
    pub(super) fence: Fence,
    pub(super) validator: projection::Pending,
}

struct WriterPublications {
    controller: String,
    watch: bool,
    approvals: BTreeMap<String, bootstrap_writer::Publication>,
    local_transfers: BTreeSet<String>,
    // Uploading an encrypted seed must not stall time-sensitive Pending renewals.
    worker: control_state::PollThread,
}

/// The coordination objects one deployment surface works on.
pub(in crate::server) struct Deployments {
    objects: Objects,
    ops: Operations,
    /// A serving process's hold on its admin directory's control-state
    /// lock (`TenantDeploymentsConfig::open`); the OS releases it on exit.
    locked_admin: Option<(PathBuf, ControlStateLock)>,
    // The directory lock excludes other processes, not simultaneous POSTs
    // using the same admin-seed claim. Never expose a partially staged file.
    seed_locks: SeedLocks,
    auto_seed_installer: bool,
    dedicated_aca_profiles: BTreeMap<String, dedicated::Slot>,
    pending_refresh: Option<control_state::PollThread>,
    installer_delivery_approvals: BTreeMap<String, String>,
    /// Whether the pending worker runs the legacy installer refresh at all.
    legacy_refresh: bool,
    writer_publications: Option<WriterPublications>,
    /// Configured `pending_writer_renewals` and the controller identity
    /// read with the control store; never installer delivery authority.
    writer_renewals: Option<(String, BTreeMap<String, bootstrap_writer::Renewal>)>,
    writer_initializations: BTreeMap<String, String>,
    // Keep only refusals. Never cache authorization from a private file.
    pending_refusals: Option<Mutex<BTreeSet<String>>>,
    #[cfg(all(test, target_os = "linux"))]
    loopback: std::sync::OnceLock<bootstrap_writer::Loopback>,
    /// The control target a serving process was opened over, whose
    /// managed identity `deliver-writer-key` authenticates to ARM as.
    control: Option<control_state::Source>,
    /// The `ready` route's control target and readiness source, from the
    /// `--tenant-deployments-file`'s optional `ready`.
    ready: Option<(control_state::Source, super::ready::Config)>,
    /// The immutable seed handoffs beside the operation records,
    /// `{ops_prefix}-seed-handoff/{operation_id}/`; `None` when that name
    /// is not a valid handoff prefix (every seed publication then refuses).
    handoff: Option<seed::Handoff>,
}

impl Deployments {
    pub(in crate::server) fn new(
        store: Arc<dyn ObjectStore>,
        control_object: &str,
        ops_prefix: &str,
    ) -> Self {
        let ops = Operations::new(store.clone(), ops_prefix);
        Self {
            objects: Objects::new(store, control_object),
            handoff: seed::Handoff::for_operations(&ops).ok(),
            ops,
            locked_admin: None,
            seed_locks: SeedLocks::default(),
            auto_seed_installer: false,
            dedicated_aca_profiles: BTreeMap::new(),
            pending_refresh: None,
            installer_delivery_approvals: BTreeMap::new(),
            legacy_refresh: false,
            writer_publications: None,
            writer_renewals: None,
            writer_initializations: BTreeMap::new(),
            pending_refusals: None,
            #[cfg(all(test, target_os = "linux"))]
            loopback: std::sync::OnceLock::new(),
            control: None,
            ready: None,
        }
    }

    pub(super) fn seed_lock(&self, operation: &str) -> Result<Arc<Mutex<()>>, ApiError> {
        let mut locks = self.seed_locks.lock().map_err(crate::server::internal)?;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(operation).and_then(Weak::upgrade) {
            return Ok(lock);
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(operation.to_owned(), Arc::downgrade(&lock));
        Ok(lock)
    }

    pub(super) fn handoff(&self) -> Result<&seed::Handoff, ApiError> {
        self.handoff.as_ref().ok_or_else(|| {
            conflict(
                "seed_handoff_unconfigured",
                "the control target's operation prefix is not a valid seed handoff prefix",
            )
        })
    }

    /// Serves `ready` from `config` over the control target `control`.
    fn with_ready(self, control: control_state::Source, config: super::ready::Config) -> Self {
        Self {
            ready: Some((control, config)),
            ..self
        }
    }

    pub(super) fn custody(&self) -> Result<seed::custody::Directory, ApiError> {
        seed::custody::Directory::open(self.locked_admin.as_ref())
    }

    /// Keep the lock alive with the adapter, but open private custody only
    /// when staging a named, enrolled reader's first encrypted launch.
    fn work_reader_source(
        &self,
        operation: Option<&str>,
        admin: Option<&Arc<(PathBuf, ControlStateLock)>>,
    ) -> Option<super::arm::ReaderTokens> {
        let operation = operation?.to_owned();
        let admin = Arc::clone(admin?);
        let ops = self.ops.clone();
        let objects = self.objects.clone();
        Some(Arc::new(move |request| {
            if request.operation != operation
                || request.key_ref.is_none()
                || request.enrollment.is_none()
            {
                return Err(super::arm::reader_source_refused());
            }
            seed::custody::Directory::open(Some(&admin))?
                .reader_credentials(&ops, &objects, request)
        }))
    }

    #[cfg(all(test, target_os = "linux"))]
    fn reader_source(&self) -> Result<super::arm::ReaderTokens, ApiError> {
        let custody = self.custody()?;
        let ops = self.ops.clone();
        let objects = self.objects.clone();
        Ok(Arc::new(move |request| {
            custody.reader_credentials(&ops, &objects, request)
        }))
    }

    /// The control-state object of `source` and the operation records beside
    /// it (blocking).
    pub(in crate::server) fn connect(
        source: &control_state::Source,
    ) -> Result<Self, cloud_recovery::RecoveryError> {
        let (store, prefix) = source.coordination()?;
        let (object, operations) = Self::names(&prefix, &source.object);
        Ok(Self::new(store, &object, &operations))
    }

    /// The names of the control-state object `object` and of the operation
    /// records beside it, under a control target's `prefix`, as every
    /// connection of a control target names them: [`Self::connect`], and
    /// a staged suffix run's one read of its control target
    /// (`trusted_invocation::Control`).
    pub(in crate::server) fn names(prefix: &str, object: &str) -> (String, String) {
        (
            format!("{prefix}{object}"),
            format!("{prefix}tenant-operations"),
        )
    }

    pub(in crate::server) fn ops(&self) -> &Operations {
        &self.ops
    }

    pub(in crate::server) fn objects(&self) -> &Objects {
        &self.objects
    }

    pub(in crate::server) fn start_pending(
        self: &Arc<Self>,
        log: Option<Arc<audit::Log>>,
    ) -> std::io::Result<()> {
        let renewal_log = log.clone();
        let publication_log = log.clone();
        self.start_pending_over(
            move |d, intent| {
                let client_id = d.client_id()?;
                if !seed::custody::delivery::recorded(&d.ops, &intent.operation_id)? {
                    let (directory, _) = d.locked_admin.as_ref().ok_or_else(state_invalid)?;
                    let proofs = worker::Proofs::production(directory, client_id.clone(), now());
                    return d.deliver_approved(intent, &proofs, |deployment, approval| {
                        deliver_writer_key(
                            d,
                            log.as_deref(),
                            "worker:installer",
                            deployment,
                            Some(&intent.operation_id),
                            client_id,
                            Some(approval),
                        )
                        .map(drop)
                    });
                }
                seed::custody::delivery::refresh_pending(
                    d,
                    intent,
                    client_id.clone(),
                    |target| cloud_backup::azure::connect(target, None),
                    |evidence| {
                        let (directory, _) = d.locked_admin.as_ref().ok_or_else(state_invalid)?;
                        evidence.read_bound_writer(directory, client_id)
                    },
                )
            },
            move |d, op, renewal| {
                let controller = renewal.controller(d)?;
                bootstrap_writer::refresh(d, renewal_log.as_deref(), op, renewal, |target| {
                    bootstrap_writer::controller_archive(d, target, controller)
                })
            },
            || {},
        )?;
        let result = self.start_publications_over(publication_log, || {});
        if result.is_err()
            && let Some(worker) = &self.pending_refresh
        {
            worker.stop();
        }
        result
    }

    fn start_publications_over(
        self: &Arc<Self>,
        log: Option<Arc<audit::Log>>,
        prepare_thread: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<()> {
        let Some(publications) = &self.writer_publications else {
            return Ok(());
        };
        let mut waiting: std::collections::VecDeque<_> = publications
            .approvals
            .keys()
            .map(|op| (op.clone(), None::<bootstrap_writer::TransferWatch>))
            .collect();
        let deployments = Arc::downgrade(self);
        let mut prepare = Some(prepare_thread);
        let mut live = bootstrap_writer::PublicationWatch::default();
        let mut live_turn = false;
        publications
            .worker
            .start("tenant-writer-publication", PENDING_INTERVAL, move || {
                let Some(d) = deployments.upgrade() else {
                    return;
                };
                let Some(grants) = &d.writer_publications else {
                    return;
                };
                if let Some(prepare) = prepare.take() {
                    prepare();
                }
                // Alternate with startup approvals so neither queue can starve.
                if grants.watch && (waiting.is_empty() || live_turn) {
                    live_turn = false;
                    live.tick(&d, log.as_deref());
                    return;
                }
                let Some((op, mut watch)) = waiting.pop_front() else {
                    return;
                };
                live_turn = true;
                let (result, event) = match &mut watch {
                    None => (
                        d.publish_candidate(&op, |d, op, approval, controller| {
                            approval.publish(d, log.as_deref(), op, |target| {
                                bootstrap_writer::controller_archive(d, target, controller)
                            })
                        }),
                        "tenant_writer_publication_failed",
                    ),
                    Some(watch) => (
                        watch.poll(&d, log.as_deref(), &op, |target| {
                            bootstrap_writer::controller_archive(&d, target, &grants.controller)
                        }),
                        "tenant_writer_transfer_failed",
                    ),
                };
                match result {
                    Ok(true) if watch.is_none() && grants.local_transfers.contains(&op) => {
                        watch = Some(bootstrap_writer::TransferWatch::default());
                    }
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(error) => log_stderr(
                        "warn",
                        "tenant_provisioning",
                        json!({"event":event,"operation_id":op,"code":error.code}).to_string(),
                    ),
                }
                waiting.push_back((op, watch));
            })
    }

    /// On restart an interrupted transfer cannot re-enter publication.
    /// Only the transfer driver can verify and reconcile its journal.
    fn publish_candidate(
        &self,
        op: &str,
        publish: impl FnOnce(&Self, &str, &bootstrap_writer::Publication, &str) -> Result<(), ApiError>,
    ) -> Result<bool, ApiError> {
        let publications = self
            .writer_publications
            .as_ref()
            .ok_or_else(state_invalid)?;
        let approval = publications.approvals.get(op).ok_or_else(state_invalid)?;
        if !self
            .objects
            .read()?
            .0
            .pending_candidates()
            .any(|id| id == op)
            || !self.ops.delivery(op)?.is_some_and(|d| d.acknowledged)
        {
            return Ok(false);
        }
        if publications.local_transfers.contains(op)
            && seed::custody::first_writer::transfer_started(&self.ops.journal(op)?)
        {
            return Ok(true);
        }
        // Do not require an unmarked slot: a crash can follow the permanent
        // profile selection but precede settlement of the publication.
        publish(self, op, approval, &publications.controller)?;
        Ok(true)
    }

    /// An acknowledgement is not authority to create an app. Require a
    /// separate operator approval for the exact retained request, and run
    /// production capacity and storage checks before the isolation adapter.
    fn deliver_approved(
        &self,
        intent: &Intent,
        proofs: &worker::Proofs,
        dispatch: impl FnOnce(&str, &ApprovedInstaller) -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let op = &intent.operation_id;
        let Payload::Create {
            archive_target: Some(target),
            ..
        } = &intent.payload
        else {
            return Err(state_invalid());
        };
        let deployment = target.deployment_id.as_deref().ok_or_else(state_invalid)?;
        let (loaded, profile, _) = linked_writer(self, deployment, Some(op))?;
        if self.installer_delivery_approvals.get(op) != Some(&intent.request_digest)
            || loaded.intent != *intent
            || sha256_hex(&serde_json::to_vec(&intent.payload).map_err(|_| state_invalid())?)
                != intent.request_digest
            || profile.installer_body(op).is_none()
        {
            return Err(seed::custody::delivery::provenance_unproven());
        }
        profile.require_bound_creates(op)?;
        seed::storage::verify(&self.ops, &profile, intent)?;
        let fence = seed_fence(&self.ops, op)?;
        let acknowledged = self.ops.delivered(op)?;
        let pending = seed::custody::delivery::pending_validator(self, intent)?;
        if pending.validator != acknowledged.credential_id {
            return Err(seed::custody::delivery::install_unproven());
        }
        self.custody()?
            .original(&self.ops, &loaded, &profile, None)?;
        let manifest = seed::published(&self.ops, self.handoff()?, op)?;
        let check = || {
            self.ops.holds(op, &fence)?;
            if self.ops.delivered(op)? != acknowledged
                || seed::custody::delivery::pending_validator(self, intent)? != pending
                || !pending_create(&self.objects.read()?.0, intent)
                || !seed::install::can_dispatch(&self.ops.journal(op)?, &manifest, &fence)
                || seed::custody::delivery::recorded(&self.ops, op)?
            {
                return Err(seed::custody::delivery::install_unproven());
            }
            Ok(())
        };
        check()?;
        proofs.preflight(profile)?;
        check()?;
        dispatch(
            deployment,
            &ApprovedInstaller {
                fence,
                validator: pending,
            },
        )
    }

    fn client_id(&self) -> Result<Option<String>, ApiError> {
        let source = self
            .control
            .as_ref()
            .ok_or_else(|| invalid("writer key delivery needs the server's control target"))?;
        cloud_recovery::target_client_id(&source.target_file).map_err(|error| {
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.code, error.message)
        })
    }

    #[cfg(all(test, target_os = "linux"))]
    fn start_pending_with(
        self: &Arc<Self>,
        refresh: impl Fn(&Self, &Intent) -> Result<(), ApiError> + Send + 'static,
    ) -> std::io::Result<()> {
        self.start_pending_over(refresh, |_, _, _| Err(state_invalid()), || {})
    }

    fn start_pending_over(
        self: &Arc<Self>,
        refresh: impl Fn(&Self, &Intent) -> Result<(), ApiError> + Send + 'static,
        renew: impl Fn(&Self, &str, &bootstrap_writer::Renewal) -> Result<(), ApiError>
        + Send
        + Sync
        + 'static,
        prepare_thread: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<()> {
        let Some(worker) = &self.pending_refresh else {
            return Ok(());
        };
        let deployments = Arc::downgrade(self);
        let mut after = String::new();
        let renew = Arc::new(renew);
        let prepare_thread = Arc::new(prepare_thread);
        let mut prepare = Some(prepare_thread.clone());
        let mut running = PendingTasks::default();
        worker.start("tenant-pending-refresh", PENDING_INTERVAL, move || {
            if let Some(prepare) = prepare.take() {
                prepare();
            }
            running.join(false);
            let Some(d) = deployments.upgrade() else {
                return;
            };
            // Never overlap legacy installer work: it may dispatch to ARM.
            let result = if d.legacy_refresh {
                d.refresh_next_with(&mut after, &refresh, &*renew)
            } else {
                d.pending_batch(
                    &mut after,
                    PENDING_BATCH - running.0.len(),
                    |snapshot, op| {
                        if running.0.iter().any(|(id, _)| id == op)
                            || (bootstrap_writer::Renewal::watched(&d, op)
                                && bootstrap_writer::Renewal::waiting(&d, op)?)
                        {
                            return Ok(false);
                        }
                        let d = d.clone();
                        let snapshot = snapshot.clone();
                        let renew = renew.clone();
                        let prepare = prepare_thread.clone();
                        let id = op.to_owned();
                        let task = std::thread::Builder::new()
                            .name("tenant-writer-renewal".into())
                            .spawn(move || {
                                prepare();
                                if let Err(error) = d.refresh_candidate(
                                    &snapshot,
                                    &id,
                                    |_, _| Err(state_invalid()),
                                    &*renew,
                                ) {
                                    Self::log_refresh_failure(&error);
                                }
                            })
                            .map_err(crate::server::internal)?;
                        running.0.push((op.to_owned(), task));
                        Ok(true)
                    },
                )
            };
            if let Err(error) = result {
                Self::log_refresh_failure(&error);
            }
        })
    }

    fn log_refresh_failure(error: &ApiError) {
        log_stderr(
            "warn",
            "tenant_provisioning",
            json!({"event":"tenant_pending_refresh_failed","code":error.code}).to_string(),
        );
    }

    #[cfg(all(test, target_os = "linux"))]
    fn refresh_next(
        &self,
        after: &mut String,
        refresh: impl FnMut(&Self, &Intent) -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        self.refresh_next_with(after, refresh, |_, _, _| Err(state_invalid()))
    }

    fn refresh_next_with(
        &self,
        after: &mut String,
        mut refresh: impl FnMut(&Self, &Intent) -> Result<(), ApiError>,
        mut renew: impl FnMut(&Self, &str, &bootstrap_writer::Renewal) -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        self.pending_batch(after, PENDING_BATCH, |snapshot, op| {
            self.refresh_candidate(snapshot, op, &mut refresh, &mut renew)
        })
    }

    /// The snapshot is a scheduling hint, never dispatch or renewal authority.
    fn pending_batch(
        &self,
        after: &mut String,
        mut remaining: usize,
        mut process: impl FnMut(&Arc<Snapshot>, &str) -> Result<bool, ApiError>,
    ) -> Result<(), ApiError> {
        if remaining == 0 {
            return Ok(());
        }
        let snapshot = Arc::new(self.objects.read()?.0);
        let mut candidates: Vec<_> = snapshot
            .pending_candidates()
            .filter(|op| {
                (self.legacy_refresh
                    && !self
                        .writer_publications
                        .as_ref()
                        .is_some_and(|p| p.approvals.contains_key(*op)))
                    || self
                        .writer_renewals
                        .as_ref()
                        .is_some_and(|(_, grants)| grants.contains_key(*op))
                    || bootstrap_writer::Renewal::watched(self, op)
            })
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        if let Some(refused) = &self.pending_refusals {
            refused
                .lock()
                .map_err(crate::server::internal)?
                .retain(|op| candidates.binary_search(&op.as_str()).is_ok());
        }
        let (wrapped, next) =
            candidates.split_at(candidates.partition_point(|op| *op <= after.as_str()));
        let started = std::time::Instant::now();
        let mut failure = None;
        for &op in next.iter().chain(wrapped) {
            op.clone_into(after);
            match process(&snapshot, op) {
                Ok(false) => {}
                Ok(true) => remaining -= 1,
                Err(error) => {
                    remaining -= 1;
                    if let Some(previous) = failure.replace(error) {
                        Self::log_refresh_failure(&previous);
                    }
                }
            }
            if remaining == 0 || started.elapsed() >= PENDING_INTERVAL {
                break;
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// Only a local watch still waiting for consent costs no work slot.
    /// It still advances the cursor and consumes the batch's time budget.
    fn refresh_candidate(
        &self,
        snapshot: &Snapshot,
        op: &str,
        refresh: impl FnOnce(&Self, &Intent) -> Result<(), ApiError>,
        renew: impl FnOnce(&Self, &str, &bootstrap_writer::Renewal) -> Result<(), ApiError>,
    ) -> Result<bool, ApiError> {
        let local = if bootstrap_writer::Renewal::watched(self, op) {
            bootstrap_writer::Renewal::poll(self, op)?
        } else {
            None
        };
        let renewal = self
            .writer_renewals
            .as_ref()
            .and_then(|(_, r)| r.get(op))
            .or(local.as_ref());
        if renewal.is_none() && !self.legacy_refresh {
            return Ok(false);
        }
        if !self
            .ops
            .delivery(op)?
            .is_some_and(|record| record.acknowledged)
        {
            return Ok(true);
        }
        // Both initialization and renewal need the original reserved
        // slot after the disposable writer transfer.
        if let Some(renewal) = renewal {
            let loaded = self.ops.load(op)?;
            let intent = &loaded.intent;
            if !reserved_create(snapshot, intent)
                || snapshot.writer_profile(&intent.tenant_id)
                    != Some(crate::server::authority::WriterProfile::DisposableV1)
                || intent.request_digest != renewal.review.request_digest
                || aca::Profile::resolve(&loaded)?.installer_body(op).is_none()
            {
                return Err(state_invalid());
            }
            let result = renew(self, op, renewal);
            if local.is_some()
                && result
                    .as_ref()
                    .is_err_and(bootstrap_writer::Renewal::decision_refused)
            {
                bootstrap_writer::Renewal::refuse(self, op)?;
            }
            return result.map(|()| true);
        }
        if !self.legacy_refresh
            || (!self.installer_delivery_approvals.contains_key(op)
                && !seed::custody::delivery::recorded(&self.ops, op)?)
        {
            return Ok(true);
        }
        let loaded = self.ops.load(op)?;
        if !pending_create(snapshot, &loaded.intent) {
            return Err(state_invalid());
        }
        if aca::Profile::resolve(&loaded)?.installer_body(op).is_some() {
            refresh(self, &loaded.intent)?;
        }
        Ok(true)
    }

    pub(in crate::server) fn stop_pending(&self) {
        // Signal both before joining: a long upload must not allow new
        // installer dispatches to start during shutdown.
        let publication = self
            .writer_publications
            .as_ref()
            .and_then(|p| p.worker.begin_stop());
        if let Some(worker) = &self.pending_refresh {
            worker.stop();
        }
        if let Some(thread) = publication {
            let _ = thread.join();
        }
    }

    /// DD-009 CR-S5-L1: the production lifecycle slot port over exactly
    /// these objects: the control state and the operation records this
    /// surface reserves slots in and binds targets to. `work` on a
    /// transfer (decision 23(a)) runs the lifecycle entry point over it.
    pub(in crate::server) fn slots(&self) -> ControlSlots<'_> {
        ControlSlots::new(&self.objects, &self.ops)
    }
}

impl Service {
    /// Serves the managed tenant-deployment routes over `deployments`.
    /// Without it they answer 409 `tenant_deployments_not_configured`.
    pub(in crate::server) fn with_tenant_deployments(
        mut self,
        deployments: Arc<Deployments>,
    ) -> Self {
        self.tenant_deployments = Some(deployments);
        self
    }

    /// Serves the managed tenant-deployment routes over an opened
    /// `--tenant-deployments-file` (vlite-server).
    pub fn with_managed_tenant_deployments(self, deployments: &TenantDeployments) -> Self {
        self.with_tenant_deployments(deployments.0.clone())
    }
}

// ---------------------------------------------------------------- runtime

/// A validated `--tenant-deployments-file`: the control-state source the
/// routes work on (`{target_file, object, shared_key_file?}`, the
/// `control-state` CLI's inputs), and optionally what the `ready` route
/// proves over: the files it reads (`ready: {gateway_trust_file,
/// authority_target_file, authority_shared_key_file?}`, the `ready` CLI's)
/// `ready: "installed"` for a generated installer or `ready: "successor"`
/// for an explicitly configured disposable writer. `writer_publication_approvals`
/// authorizes only encrypted seed archival, never delivery or renewal.
/// Nothing is contacted yet.
pub struct TenantDeploymentsConfig {
    source: control_state::Source,
    auto_seed_installer: bool,
    dedicated_aca_profiles: BTreeMap<String, dedicated::Slot>,
    refresh_pending_installers: bool,
    installer_delivery_approvals: BTreeMap<String, String>,
    writer_publication_approvals: BTreeMap<String, bootstrap_writer::Publication>,
    watch_writer_publications: bool,
    watch_writer_pending: bool,
    local_writer_transfers: BTreeSet<String>,
    pending_writer_renewals: BTreeMap<String, bootstrap_writer::Renewal>,
    pending_writer_initializations: BTreeMap<String, String>,
    ready: Option<super::ready::Config>,
}

fn runtime_invalid(detail: impl std::fmt::Display) -> String {
    format!("tenant_deployments_invalid: {detail}")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallerApproval {
    operation_id: String,
    request_digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriterGrant {
    operation_id: String,
    request: bootstrap_writer::Input,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingInitialization {
    operation_id: String,
    approval_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    target_file: PathBuf,
    object: String,
    #[serde(default)]
    auto_seed_installer: bool,
    #[serde(default)]
    dedicated_aca_profiles: Vec<dedicated::Profile>,
    #[serde(default)]
    refresh_pending_installers: bool,
    #[serde(default)]
    installer_delivery_approvals: Vec<InstallerApproval>,
    #[serde(default)]
    writer_publication_approvals: Vec<WriterGrant>,
    #[serde(default)]
    watch_writer_publications: bool,
    #[serde(default)]
    watch_writer_pending: bool,
    #[serde(default)]
    local_writer_transfers: Vec<String>,
    #[serde(default)]
    pending_writer_renewals: Vec<WriterGrant>,
    #[serde(default)]
    pending_writer_initializations: Vec<PendingInitialization>,
    #[serde(default)]
    shared_key_file: Option<PathBuf>,
    #[serde(default)]
    ready: Option<super::ready::Config>,
}

impl TenantDeploymentsConfig {
    pub fn read(path: &std::path::Path) -> Result<Self, String> {
        use crate::server::gateway_trust::{MAX_CONFIG_BYTES, read_bounded};
        let bytes = read_bounded(path, MAX_CONFIG_BYTES, "tenant deployments file")
            .map_err(runtime_invalid)?;
        let file: ConfigFile = serde_json::from_slice(&bytes).map_err(runtime_invalid)?;
        let source = control_state::Source {
            target_file: file.target_file,
            object: file.object,
            shared_key_file: file.shared_key_file,
        };
        source.validate().map_err(runtime_invalid)?;
        let mut approvals = BTreeMap::new();
        for approval in file.installer_delivery_approvals {
            if !file.refresh_pending_installers
                || !is_hex(&approval.operation_id, 32)
                || !is_hex(&approval.request_digest, 64)
                || approvals
                    .insert(approval.operation_id, approval.request_digest)
                    .is_some()
            {
                return Err(runtime_invalid(
                    "installer delivery requires refresh_pending_installers and unique operation IDs with exact request digests",
                ));
            }
        }
        let mut publications = BTreeMap::new();
        for entry in file.writer_publication_approvals {
            let publication =
                bootstrap_writer::Publication::new(entry.request).map_err(runtime_invalid)?;
            if !is_hex(&entry.operation_id, 32)
                || approvals.contains_key(&entry.operation_id)
                || publications
                    .insert(entry.operation_id, publication)
                    .is_some()
            {
                return Err(runtime_invalid(
                    "writer publication requires unique operation IDs without installer approvals",
                ));
            }
        }
        let mut local_transfers = BTreeSet::new();
        for op in file.local_writer_transfers {
            if !publications.contains_key(&op) || !local_transfers.insert(op) {
                return Err(runtime_invalid(
                    "local writer transfers require unique operation IDs with matching publication approvals",
                ));
            }
        }
        let mut renewals = BTreeMap::new();
        for entry in file.pending_writer_renewals {
            let renewal = bootstrap_writer::Renewal::new(entry.request).map_err(runtime_invalid)?;
            if !is_hex(&entry.operation_id, 32)
                || approvals.contains_key(&entry.operation_id)
                || publications.contains_key(&entry.operation_id)
                || renewals.insert(entry.operation_id, renewal).is_some()
            {
                return Err(runtime_invalid(
                    "pending writer renewals require unique operation IDs without installer or publication approvals",
                ));
            }
        }
        let mut initializations = BTreeMap::new();
        for entry in file.pending_writer_initializations {
            if !renewals.contains_key(&entry.operation_id)
                || !is_hex(&entry.approval_sha256, 64)
                || initializations
                    .insert(entry.operation_id, entry.approval_sha256)
                    .is_some()
            {
                return Err(runtime_invalid(
                    "each pending writer initialization needs a unique matching renewal and exact configuration approval digest",
                ));
            }
        }
        if file.watch_writer_pending && !file.watch_writer_publications {
            return Err(runtime_invalid(
                "watch_writer_pending requires watch_writer_publications",
            ));
        }
        if matches!(file.ready, Some(super::ready::Config::Successor))
            && renewals.is_empty()
            && !file.watch_writer_pending
        {
            return Err(runtime_invalid(
                "successor readiness requires pending_writer_renewals or watch_writer_pending",
            ));
        }
        let profiles = dedicated::catalog(file.dedicated_aca_profiles)?;
        if !profiles.is_empty()
            && (!file.auto_seed_installer
                || !file.watch_writer_pending
                || !matches!(file.ready, Some(super::ready::Config::Successor))
                || profiles.keys().any(|op| {
                    approvals.contains_key(op)
                        || publications.contains_key(op)
                        || renewals.contains_key(op)
                }))
        {
            return Err(runtime_invalid(
                "dedicated ACA profiles need automatic seeding, watched writer publication and Pending, successor readiness and no other grants for the same Create",
            ));
        }
        Ok(Self {
            source,
            auto_seed_installer: file.auto_seed_installer,
            dedicated_aca_profiles: profiles,
            refresh_pending_installers: file.refresh_pending_installers,
            installer_delivery_approvals: approvals,
            writer_publication_approvals: publications,
            watch_writer_publications: file.watch_writer_publications,
            watch_writer_pending: file.watch_writer_pending,
            local_writer_transfers: local_transfers,
            pending_writer_renewals: renewals,
            pending_writer_initializations: initializations,
            ready: file.ready,
        })
    }

    /// Takes the admin directory's control-state lock for the process's
    /// lifetime (so `tenant-deployment` and `control-state` cannot change
    /// the tenants this server holds; else `admin_dir_busy`) and builds the
    /// store client. Writes nothing to the store and contacts nothing.
    /// Blocking: call off the async runtime.
    pub fn open(self, admin_directory: &std::path::Path) -> Result<TenantDeployments, String> {
        use crate::server::gateway_mode::CONTROL_STATE_LOCK;
        let io = |what: &'static str| {
            move |error: std::io::Error| format!("admin_dir_invalid: {what}: {}", error.kind())
        };
        std::fs::create_dir_all(admin_directory).map_err(io("admin directory"))?;
        let directory = std::fs::canonicalize(admin_directory).map_err(io("admin directory"))?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join(CONTROL_STATE_LOCK))
            .map_err(io("control-state lock"))?;
        let lock = ControlStateLock::acquire(lock).map_err(|_| {
            "admin_dir_busy: another process holds this admin directory's control-state lock"
                .to_owned()
        })?;
        // Both grants reuse bootstrap-writer's single read of the control
        // target: a dedicated managed controller on the default endpoint.
        let publish =
            self.watch_writer_publications || !self.writer_publication_approvals.is_empty();
        let (deployments, writer_publications, writer_renewals) =
            if self.pending_writer_renewals.is_empty() && !publish {
                let deployments = Deployments::connect(&self.source)
                    .map_err(|error| format!("{}: {}", error.code, error.message))?;
                (deployments, None, None)
            } else {
                let (deployments, controller) = bootstrap_writer::connect(&self.source)?;
                if self
                    .dedicated_aca_profiles
                    .values()
                    .any(|slot| slot.uses(&controller))
                {
                    return Err(runtime_invalid(
                        "the controller must be distinct from both dedicated workload identities",
                    ));
                }
                if self
                    .pending_writer_renewals
                    .values()
                    .map(|r| &r.review)
                    .chain(
                        self.writer_publication_approvals
                            .values()
                            .map(|p| &p.review),
                    )
                    .any(|review| {
                        review
                            .managed_writer()
                            .is_none_or(|writer| writer.eq_ignore_ascii_case(&controller))
                    })
                {
                    return Err(runtime_invalid(
                        "the controller must not be a configured grant's writer identity",
                    ));
                }
                (
                    deployments,
                    publish.then(|| WriterPublications {
                        controller: controller.clone(),
                        watch: self.watch_writer_publications,
                        approvals: self.writer_publication_approvals,
                        local_transfers: self.local_writer_transfers,
                        worker: control_state::PollThread::default(),
                    }),
                    (!self.pending_writer_renewals.is_empty())
                        .then_some((controller, self.pending_writer_renewals)),
                )
            };
        let deployments = match self.ready {
            Some(config) => deployments.with_ready(self.source.clone(), config),
            None => deployments,
        };
        let deployments = Deployments {
            locked_admin: Some((directory, lock)),
            auto_seed_installer: self.auto_seed_installer,
            dedicated_aca_profiles: self.dedicated_aca_profiles,
            installer_delivery_approvals: self.installer_delivery_approvals,
            pending_refresh: (self.refresh_pending_installers
                || writer_renewals.is_some()
                || self.watch_writer_pending)
                .then(control_state::PollThread::default),
            pending_refusals: self.watch_writer_pending.then(Mutex::default),
            legacy_refresh: self.refresh_pending_installers,
            writer_publications,
            writer_renewals,
            writer_initializations: self.pending_writer_initializations,
            control: Some(self.source),
            ..deployments
        };
        if self.watch_writer_publications {
            deployments.custody().map_err(|e| runtime_invalid(e.code))?;
        }
        Ok(TenantDeployments(Arc::new(deployments)))
    }
}

/// An opened `--tenant-deployments-file`, for
/// `Service::with_managed_tenant_deployments`.
pub struct TenantDeployments(Arc<Deployments>);

// --------------------------------------------------------------- requests

/// An intent submission: the typed request plus the exact UTF-8 content of
/// every profile, rule or policy it references by digest.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submission {
    idempotency_key: String,
    #[serde(deserialize_with = "dedicated::unbound_request")]
    request: Payload,
    #[serde(default)]
    contents: Vec<String>,
}

/// A generation-bound action request. The key is never part of the
/// request digest or of any stored record.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ActionRequest {
    #[serde(skip_serializing)]
    idempotency_key: String,
    expected_operation_generation: u64,
    expected_lifecycle_generation: u64,
    #[serde(default)]
    expected_receipt: Option<String>,
    #[serde(default)]
    ack_irreversible: bool,
    /// DD-002: the explicit grant of the candidate credential that
    /// `issue-credentials` or `replace-credentials` mints; never defaulted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grant: Option<GrantInput>,
    /// DD-002: the delivery generation and credential ID being acknowledged
    /// or replaced, exactly as a status read or the delivery reported them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credential_id: Option<String>,
}

/// The grant of a create's candidate credential, checked by the rules of
/// the credential API before anything is persisted. Always bound to the
/// operation's tenant and seeded lineage; the request cannot name either.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantInput {
    name: String,
    operations: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    graphs: Option<Vec<String>>,
    expires_unix_ms: u64,
}

impl GrantInput {
    fn grant(&self) -> CandidateGrant {
        CandidateGrant {
            name: self.name.clone(),
            operations: self.operations.clone(),
            graphs: self.graphs.clone(),
            expires_unix_ms: self.expires_unix_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Resume,
    Cancel,
    IssueCredentials,
    AcknowledgeDelivery,
    ReplaceCredentials,
    IssueApplicationKey,
    ReplaceApplicationKey,
    Rollback,
    Release,
}

impl Verb {
    const ALL: [Self; 9] = [
        Self::Resume,
        Self::Cancel,
        Self::IssueCredentials,
        Self::AcknowledgeDelivery,
        Self::ReplaceCredentials,
        Self::IssueApplicationKey,
        Self::ReplaceApplicationKey,
        Self::Rollback,
        Self::Release,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Resume => "resume",
            Self::Cancel => "cancel",
            Self::IssueCredentials => "issue-credentials",
            Self::AcknowledgeDelivery => "acknowledge-delivery",
            Self::ReplaceCredentials => "replace-credentials",
            Self::IssueApplicationKey => "issue-application-key",
            Self::ReplaceApplicationKey => "replace-application-key",
            Self::Rollback => "rollback",
            Self::Release => "release",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|verb| verb.name() == name)
    }

    fn application(self) -> bool {
        matches!(
            self,
            Self::IssueApplicationKey | Self::ReplaceApplicationKey
        )
    }

    fn mints(self) -> bool {
        self.application() || matches!(self, Self::IssueCredentials | Self::ReplaceCredentials)
    }
}

/// DD-002: refuses delivery fields a verb does not take, or lacks, before
/// anything is read or persisted.
fn delivery_fields(
    verb: Verb,
    request: &ActionRequest,
    now: u64,
) -> Result<Option<credentials::GrantOps>, ApiError> {
    let quoted = request.delivery_generation.is_some() || request.credential_id.is_some();
    let complete = request.delivery_generation.is_some_and(|g| g > 0)
        && request.credential_id.as_deref().is_some_and(text);
    let (grant, quote) = match verb {
        Verb::IssueCredentials | Verb::IssueApplicationKey => (true, false),
        Verb::AcknowledgeDelivery => (false, true),
        Verb::ReplaceCredentials | Verb::ReplaceApplicationKey => (true, true),
        _ => (false, false),
    };
    if request.grant.is_some() != grant || (quote && !complete) || (!quote && quoted) {
        return Err(invalid(
            "issue actions take a grant; acknowledge-delivery takes delivery_generation and credential_id; replacement takes all three; no other action takes any",
        ));
    }
    request
        .grant
        .as_ref()
        .map(|input| {
            credentials::candidate_grant(
                &input.name,
                &input.operations,
                input.graphs.as_deref(),
                input.expires_unix_ms,
                now,
            )
        })
        .transpose()
}

/// The delivery an action reports: IDs and generations, never a secret.
fn delivery_view(delivery: &Delivery) -> Value {
    json!({
        "generation": delivery.generation,
        "credential_id": delivery.credential_id,
        "acknowledged": delivery.acknowledged,
        "revoked": delivery.revoked,
    })
}

/// One persisted action, under `actions/<sha256(principal, key)>.json`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionRecord {
    schema: String,
    operation_id: String,
    principal: String,
    action: String,
    request_digest: String,
    accepted_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
}

fn not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "operation_not_found",
        "no such operation",
    )
}

fn unavailable_transition(message: &'static str) -> ApiError {
    conflict("transition_unavailable", message)
}

// ------------------------------------------------------------------- core

/// Checks a submission against its route, then accepts it (ITEM-001).
fn accept(
    deployments: &Deployments,
    actor: &str,
    kind: Kind,
    tenant: Option<&str>,
    submission: Submission,
    now: u64,
) -> Result<Accepted, ApiError> {
    accept_bound(deployments, actor, kind, tenant, submission, now, None)
}

fn accept_bound(
    deployments: &Deployments,
    actor: &str,
    kind: Kind,
    tenant: Option<&str>,
    submission: Submission,
    now: u64,
    paired_create: Option<&Intent>,
) -> Result<Accepted, ApiError> {
    let payload = submission.request;
    if payload.kind() != kind || payload.tenant_id() != tenant {
        return Err(invalid(
            "the request kind or tenant does not match the route",
        ));
    }
    // The tenant store's bound, checked before anything is persisted.
    if let Payload::Create { name, .. } = &payload
        && name.len() > 64
    {
        return Err(invalid(
            "the tenant name must be 1..64 printable characters",
        ));
    }
    let contents: Vec<Vec<u8>> = submission
        .contents
        .into_iter()
        .map(String::into_bytes)
        .collect();
    // Refuse an unverifiable custody host before committing even the
    // intent. Ordinary creates and non-create commands need no key store.
    let lock = (kind == Kind::Create && deployments.locked_admin.is_some())
        .then(|| {
            deployments.seed_lock(&Operations::operation_id(
                actor,
                &submission.idempotency_key,
            ))
        })
        .transpose()?;
    let _guard = lock
        .as_ref()
        .map(|lock| lock.lock().map_err(crate::server::internal))
        .transpose()?;
    let mut custody = None;
    let accepted = deployments.ops.accept_with_custody(
        (actor, &submission.idempotency_key),
        &payload,
        &contents,
        now,
        |new_profile| {
            let op = Operations::operation_id(actor, &submission.idempotency_key);
            // ITEM-010: before custody, any key or storage claim.
            if let (Some(profile), Payload::Create { archive_target, .. }) = (new_profile, &payload)
                && let Some(target) = archive_target
                && profile.installer_body(&op).is_some()
            {
                super::archive_target::check_namespace(target, false)?;
                super::archive_target::check_static(&deployments.ops, target, None)?;
            }
            custody = Some(deployments.custody()?);
            if let Some(profile) = new_profile {
                seed::storage::available(&deployments.ops, profile, &op)?;
            }
            Ok(())
        },
        |op, digest| {
            dedicated::reserve_keys(
                &deployments.ops,
                actor,
                &submission.idempotency_key,
                &payload,
                op,
                digest,
                paired_create,
            )
        },
    )?;
    if let Some(directory) = custody {
        let loaded = deployments.ops.load(&accepted.intent.operation_id)?;
        let profile = aca::Profile::resolve(&loaded)?;
        directory.original(&deployments.ops, &loaded, &profile, Some(&accepted))?;
        seed::storage::bind(&deployments.ops, &profile, &loaded.intent)?;
    }
    Ok(accepted)
}

/// `create` only: the local tenant under the persisted ID (idempotent).
/// The caller serializes tenant mutations.
fn local_tenant(
    store: &tenants::Store,
    log: Option<&audit::Log>,
    intent: &Intent,
) -> Result<tenants::Tenant, ApiError> {
    let Payload::Create {
        name, max_vectors, ..
    } = &intent.payload
    else {
        return Err(state_invalid());
    };
    store.create_with_id(
        log,
        &intent.tenant_id,
        name,
        *max_vectors,
        &intent.operation_id,
    )
}

/// Publishes a `create` reservation, with the tenant's metadata, unrouted,
/// in one generation unless the operation already ended. Every other kind
/// reserves nothing here: only its plan-anchored actuator reserves, in a
/// CAS bound to the released predecessor and route its plan read
/// (`reserve_after`). A planless slot would be refused by that actuator, and
/// cancelling it would leave a cancelled anchor without a plan for later
/// operations to follow.
fn reserve_for(
    deployments: &Deployments,
    intent: &Intent,
    tenant: Option<&tenants::Tenant>,
    now: u64,
) -> Result<(), ApiError> {
    if deployments.ops.terminal(&intent.operation_id)?.is_some() {
        return Ok(());
    }
    let Some(tenant) = tenant else {
        return Ok(());
    };
    lifecycle_cas(
        &deployments.objects,
        now,
        |snapshot| holds(snapshot, intent).is_some(),
        |current| {
            current.with_tenant(tenant)?.reserve(
                &intent.tenant_id,
                &intent.operation_id,
                Kind::Create,
                &intent.request_digest,
            )
        },
    )
    .map(drop)
}

/// The values an action must quote to act on the current state.
#[derive(Debug, PartialEq, Eq)]
struct Tokens {
    operation_generation: u64,
    lifecycle_generation: u64,
    receipt: Option<String>,
}

pub(super) fn receipt_digest(receipt: &Receipt) -> String {
    sha256_hex(&serde_json::to_vec(receipt).expect("a receipt always serializes"))
}

fn tokens(
    intent: &Intent,
    snapshot: &Snapshot,
    journal: &Journal,
    terminal: Option<&Terminal>,
) -> Tokens {
    let held = match holds(snapshot, intent) {
        Some(Slot::Reserved {
            receipt: Some(receipt),
            ..
        }) => Some(receipt_digest(receipt)),
        _ => None,
    };
    let sealed = match terminal.map(|t| &t.outcome) {
        Some(TerminalOutcome::Succeeded { receipt }) => Some(receipt_digest(receipt)),
        _ => None,
    };
    Tokens {
        operation_generation: journal.generation,
        lifecycle_generation: snapshot
            .lifecycle(&intent.tenant_id)
            .map_or(0, |entry| entry.generation),
        receipt: held.or(sealed),
    }
}

/// The requested state with secret version names reduced to a count.
fn desired(payload: &Payload) -> Value {
    let mut value = serde_json::to_value(payload).unwrap_or(Value::Null);
    if let Payload::Create {
        secret_versions, ..
    } = payload
    {
        value["secret_versions"] = json!(secret_versions.len());
        if let Some(target) = value
            .get_mut("archive_target")
            .and_then(Value::as_object_mut)
        {
            target.remove("dedicated_reader");
        }
    }
    value
}

pub(super) fn can_finish_cancel(outcome: Option<&TerminalOutcome>, slot: Option<&Slot>) -> bool {
    matches!(
        (outcome, slot),
        (
            Some(TerminalOutcome::Cancelled),
            Some(Slot::Reserved {
                cancellation_requested: true,
                receipt: None,
                ..
            })
        )
    )
}

/// Where an operation stands, as `render` reads it from its payload, its
/// slot and the control state's withdrawals.
#[derive(Clone, Copy, Debug)]
struct Standing {
    /// The payload creates a tenant.
    create: bool,
    /// The payload would run readers, which pin sets (ITEM-008).
    pins_sets: bool,
    reserved: bool,
    cancelling: bool,
    activated: bool,
    withdrawn: bool,
    release_pending: bool,
    /// The tenant has a published route.
    routed: bool,
    /// DD-009 decision 23(a): a transfer's own standing; `None` for every
    /// other kind.
    transfer: Option<TransferStanding>,
}

/// DD-009 decision 23(a): where a transfer stands beyond its slot, for its
/// next step: its binding, its claim and its phase two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransferStanding {
    /// Its target is not bound to its reservation yet.
    Unbound,
    /// Bound, and no work attempt has claimed it.
    Ready,
    /// A work attempt claimed it, and its phase two shows no dispatch.
    Claimed,
    /// T was dispatched and its outcome is not settled.
    Dispatched,
    /// T landed, is sealed, and the operation journal records it; T moved
    /// a record with a head, so the transfer keeps its slot for its suffix
    /// (decision 23(f)).
    Landed,
    /// As `Landed`, but T was headless (the record it moved had no head):
    /// for an unrouted tenant, `work` ends the transfer (decision 28).
    LandedHeadless,
    /// T landed and is sealed, but the attempt that sent it ended before
    /// recording it in the operation journal (DD-009 decision 28).
    Unrecorded,
    /// Its records could not be read.
    Unknown,
}

impl TransferStanding {
    const ALL: [Self; 8] = [
        Self::Unbound,
        Self::Ready,
        Self::Claimed,
        Self::Dispatched,
        Self::Landed,
        Self::LandedHeadless,
        Self::Unrecorded,
        Self::Unknown,
    ];

    /// `intent`'s standing when it is a transfer, read from its binding,
    /// its journal's claim and its phase two. An unreadable record is
    /// `Unknown`, never a guess.
    fn of(ops: &Operations, intent: &Intent, journal: &Journal) -> Option<Self> {
        if intent.kind() != Kind::Transfer {
            return None;
        }
        let read = || -> Result<Self, ApiError> {
            Ok(match transfer::stage(ops, intent)? {
                Stage::Landed {
                    receipt, headless, ..
                } => match (transfer::journaled(intent, journal, &receipt)?, headless) {
                    (false, _) => Self::Unrecorded,
                    (true, true) => Self::LandedHeadless,
                    (true, false) => Self::Landed,
                },
                Stage::Dispatched => Self::Dispatched,
                Stage::Absent | Stage::NotDispatched if journal.attempt.is_some() => Self::Claimed,
                Stage::Absent | Stage::NotDispatched => match ops.binding(&intent.operation_id)? {
                    Some(_) => Self::Ready,
                    None => Self::Unbound,
                },
            })
        };
        Some(read().unwrap_or(Self::Unknown))
    }
}

/// The phase and the next step `render` shows: the terminal outcome first,
/// then the standing. The served OpenAPI names exactly these phases
/// (`the_served_operation_phases_are_exactly_those_rendered`).
fn shown(outcome: Option<&TerminalOutcome>, standing: Standing) -> (&'static str, &'static str) {
    let s = standing;
    match outcome {
        // DD-009 slice E6: a transfer its suffix sealed releases its guard,
        // then its slot; `work` finishes either step if it stopped.
        Some(TerminalOutcome::Succeeded { .. }) if s.transfer.is_some() && s.reserved => (
            "succeeded",
            "the transfer completed and is sealed, but its reservation is not released yet: run tenant-deployment work --operation <operation_id> --authority-target-file <file> again to release it (T is not sent again)",
        ),
        Some(TerminalOutcome::Succeeded { .. }) if s.transfer.is_some() => (
            "succeeded",
            "none: the transfer ended; the successor writer serves the tenant's route at the next epoch",
        ),
        Some(TerminalOutcome::Succeeded { .. }) => ("succeeded", "none: the operation ended"),
        Some(TerminalOutcome::Cancelled) if s.release_pending => {
            ("cancelled", "cancel again to release the reservation")
        }
        Some(TerminalOutcome::Cancelled) => ("cancelled", "none: the operation ended"),
        Some(TerminalOutcome::Retired) => (
            "retired",
            "none: the route is removed, the apps are stopped and all data is retained",
        ),
        // DD-009 decision 28: a headless transfer that ended at T.
        Some(TerminalOutcome::Transferred { .. }) if s.reserved => (
            "succeeded",
            "T landed and the transfer is sealed, but its reservation is not released yet: run tenant-deployment work --operation <operation_id> --authority-target-file <file> again to release it (T is not sent again)",
        ),
        Some(TerminalOutcome::Transferred { .. }) => (
            "succeeded",
            "none: the operation ended; the writer authority moved to its next epoch and the successor writer may claim it",
        ),
        // DD-009 slice E4/E6: a transfer's suffix published its successor
        // route; it stays reserved until its suffix seals it.
        None if s.activated && s.transfer.is_some() => (
            "activated",
            "the successor writer's route is published at the next epoch; the transfer stays reserved until its remaining steps (reader closure, image classification and the seal) complete, and it cannot be cancelled; T is not sent again",
        ),
        None if s.activated => (
            "activated",
            "retire the tenant to undo; delivery and release handlers are not available yet",
        ),
        None if s.cancelling
            && matches!(
                s.transfer,
                Some(
                    TransferStanding::Dispatched
                        | TransferStanding::Landed
                        | TransferStanding::LandedHeadless
                        | TransferStanding::Unrecorded
                )
            ) =>
        {
            (
                "cancelling",
                "T was dispatched before the cancellation took effect, so this transfer cannot be cancelled (nothing goes back past T); it stays reserved until its transfer is settled",
            )
        }
        None if s.cancelling => (
            "cancelling",
            "cancel again to seal and release the reservation",
        ),
        None if s.withdrawn => (
            "cancelling",
            "cancel again to seal the withdrawal; nothing is reserved",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::Unbound) => (
            "reserved",
            "the target is not bound to the reservation yet: submit the same transfer request again, or cancel the transfer to release the reservation",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::Ready) => (
            "reserved",
            "run tenant-deployment work --operation <operation_id> --authority-target-file <file> to transfer the authority (T), or cancel the transfer to release the reservation",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::Claimed) => (
            "reserved",
            "a work attempt claimed this transfer and only it may continue (OD-002); if it ended before T was dispatched, cancel the transfer and submit a new one from a fresh transfer-report",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::Dispatched) => (
            "reserved",
            "T was dispatched and its outcome is not settled: do not cancel; the transfer stays reserved until it is settled",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::LandedHeadless) && !s.routed => {
            (
                "reserved",
                "T landed: run tenant-deployment work --operation <operation_id> --authority-target-file <file> again to end the transfer (seal it and release the reservation); T is not sent again",
            )
        }
        None if s.reserved
            && matches!(
                s.transfer,
                Some(TransferStanding::Landed | TransferStanding::LandedHeadless)
            ) =>
        {
            (
                "reserved",
                "T landed: the authority is at the next epoch and the successor writer may claim once writes are enabled; the transfer stays reserved until its remaining steps complete",
            )
        }
        None if s.reserved && s.transfer == Some(TransferStanding::Unrecorded) => (
            "reserved",
            "T landed, but the work attempt that sent it ended before recording it in this operation's journal, so no work attempt can end the transfer yet: it stays reserved; do not cancel it",
        ),
        None if s.reserved && s.transfer == Some(TransferStanding::Unknown) => (
            "reserved",
            "the transfer's records could not be read; read its status again before acting",
        ),
        None if s.reserved && s.pins_sets => (
            "reserved",
            "reader fleets are blocked until reader pin scope is proven (ITEM-008); cancel to release the reservation",
        ),
        None if s.reserved => (
            "reserved",
            "cloud execution is blocked (OD-002); cancel to release the reservation",
        ),
        None if s.transfer.is_some() => (
            "accepted",
            "nothing is reserved: submit the same transfer request again to reserve the tenant, or cancel the transfer to withdraw it",
        ),
        None if !s.create && s.pins_sets => (
            "accepted",
            "nothing is reserved: only the plan-anchored actuator reserves, and reader fleets are blocked until reader pin scope is proven (ITEM-008)",
        ),
        None if !s.create => (
            "accepted",
            "nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)",
        ),
        None => (
            "accepted",
            "resubmit the same request to reserve the tenant",
        ),
    }
}

/// The redacted status view: never the idempotency key or its digest,
/// retained content, tokens or secret version names.
fn render(
    intent: &Intent,
    snapshot: &Snapshot,
    journal: &Journal,
    terminal: Option<&Terminal>,
    delivery: Option<&Delivery>,
    transfer: Option<TransferStanding>,
) -> Value {
    let slot = holds(snapshot, intent);
    let (reserved, cancelling, activated) = match slot {
        Some(Slot::Reserved {
            cancellation_requested,
            receipt,
            ..
        }) => (true, *cancellation_requested, receipt.is_some()),
        _ => (false, false, false),
    };
    let withdrawn = snapshot.withdrawn(&intent.tenant_id, &intent.operation_id);
    let outcome = terminal.map(|t| &t.outcome);
    let release_pending = can_finish_cancel(outcome, slot);
    let (phase, next_step) = shown(
        outcome,
        Standing {
            create: matches!(intent.payload, Payload::Create { .. }),
            pins_sets: pins_sets(&intent.payload),
            reserved,
            cancelling,
            activated,
            withdrawn,
            release_pending,
            routed: snapshot.record_for(&intent.tenant_id).is_some(),
            transfer,
        },
    );
    let tokens = tokens(intent, snapshot, journal, terminal);
    let uncertain = journal
        .steps
        .iter()
        .filter(|step| step.outcome == StepOutcome::Uncertain {})
        .count();
    let mut status = json!({
        "operation_id": intent.operation_id,
        "kind": intent.kind(),
        "tenant_id": intent.tenant_id,
        "phase": phase,
        "next_step": next_step,
        "operation_generation": tokens.operation_generation,
        "lifecycle_generation": tokens.lifecycle_generation,
        "control_generation": snapshot.generation(),
        "receipt_digest": tokens.receipt,
        "created_unix_ms": intent.created_unix_ms,
        "desired": desired(&intent.payload),
        "observed": {
            "reserved": reserved,
            "routed": snapshot.record_for(&intent.tenant_id).is_some(),
            "cancellation_requested": cancelling || withdrawn,
            "release_pending": release_pending,
            "journal_steps": journal.steps.len(),
            "uncertain_steps": uncertain,
            "terminal": terminal.is_some(),
            // DD-002: IDs only; a lost token is recovered by replacement.
            "credential_delivery": delivery.map(|delivery| json!({
                "generation": delivery.generation,
                "credential_id": delivery.credential_id,
                "acknowledged": delivery.acknowledged,
            })),
        },
    });
    if matches!(&intent.payload, Payload::Create { archive_target: Some(target), .. }
        if target.deployment_id.is_some())
    {
        status["request_digest"] = json!(intent.request_digest);
        if matches!(outcome, Some(TerminalOutcome::Succeeded { .. }))
            && snapshot.writer_profile(&intent.tenant_id)
                == Some(authority::WriterProfile::DisposableV1)
            && matches!(
                snapshot.lifecycle(&intent.tenant_id).map(|l| &l.slot),
                Some(Slot::Released { .. })
            )
            && snapshot.record_for(&intent.tenant_id).is_some()
        {
            status["observed"]["application_key"] = application_key::view(snapshot, intent);
        }
        if phase == "reserved" && !activated && journal.attempt.as_deref() == Some(SEED_ATTEMPT) {
            status["next_step"] = json!(match delivery {
                _ if seed::custody::first_writer::started(journal) =>
                    match (journal.steps.len(), uncertain) {
                        (2, 0) =>
                            "review the bootstrap-writer loss report and explicitly acknowledge the transfer",
                        (3, 0) =>
                            "first writer transfer recorded; retain custody pending qualified startup and activation",
                        _ =>
                            "reconcile bootstrap-writer with the original request; do not dispatch a legacy installer",
                    },
                None =>
                    "verify seed publication, then issue a read-only validator with collection read access",
                Some(d) if !d.acknowledged =>
                    "store the candidate token safely, then acknowledge that exact credential",
                _ if uncertain > 0 =>
                    "reconcile the existing writer installation; do not repeat the create",
                _ =>
                    "check writer delivery and readiness; production routing requires separate qualification",
            });
        }
    }
    status
}

fn load_inputs(deployments: &Deployments, operation_id: &str) -> Result<Loaded, ApiError> {
    // Also keeps a caller-chosen ID out of object names.
    if !is_hex(operation_id, 32) {
        return Err(not_found());
    }
    deployments.ops.load(operation_id)
}

fn load(deployments: &Deployments, operation_id: &str) -> Result<Intent, ApiError> {
    Ok(load_inputs(deployments, operation_id)?.intent)
}

fn view(deployments: &Deployments, intent: &Intent) -> Result<Value, ApiError> {
    let journal = deployments.ops.journal(&intent.operation_id)?;
    let terminal = deployments.ops.terminal(&intent.operation_id)?;
    let delivery = deployments.ops.delivery(&intent.operation_id)?;
    let transfer = TransferStanding::of(&deployments.ops, intent, &journal);
    let (snapshot, _) = deployments.objects.read()?;
    let mut status = render(
        intent,
        &snapshot,
        &journal,
        terminal.as_ref(),
        delivery.as_ref(),
        transfer,
    );
    if let Some(binding) = dedicated::binding(&intent.payload) {
        status["dedicated_aca"] = binding.status(&deployments.ops, intent)?;
    }
    Ok(status)
}

fn status(deployments: &Deployments, operation_id: &str) -> Result<Value, ApiError> {
    view(deployments, &load(deployments, operation_id)?)
}

/// The CLI status: [`status`] and, for a transfer, its phase two
/// (`transfer::view`) or why that could not be read. HTTPS never exposes
/// phase two through the status view.
fn cli_status(deployments: &Deployments, operation_id: &str) -> Result<Value, ApiError> {
    let intent = load(deployments, operation_id)?;
    let mut status = json!({"operation": view(deployments, &intent)?});
    match transfer::view(&deployments.ops, &intent) {
        Ok(Some(transfer)) => status["transfer"] = transfer,
        Ok(None) => {}
        Err(error) => {
            status["transfer"] = json!({"error": {"code": error.code, "message": error.message}})
        }
    }
    Ok(status)
}

/// ITEM-023: one page of [`status`] views, ascending by operation ID after
/// the exclusive cursor. Reads only the page's records, then the control
/// state once; `next_after` is an opaque cursor iff more operations follow.
fn list(
    deployments: &Deployments,
    cursor: Option<&OperationCursor>,
    limit: usize,
) -> Result<Value, ApiError> {
    let OperationIdPage { ids, next_after } = deployments.ops.ids(cursor, limit)?;
    let mut records = Vec::with_capacity(ids.len());
    for id in &ids {
        let intent = load(deployments, id)?;
        let journal = deployments.ops.journal(id)?;
        let terminal = deployments.ops.terminal(id)?;
        let delivery = deployments.ops.delivery(id)?;
        let transfer = TransferStanding::of(&deployments.ops, &intent, &journal);
        records.push((intent, journal, terminal, delivery, transfer));
    }
    let (snapshot, _) = deployments.objects.read()?;
    let operations: Vec<Value> = records
        .iter()
        .map(|(intent, journal, terminal, delivery, transfer)| {
            render(
                intent,
                &snapshot,
                journal,
                terminal.as_ref(),
                delivery.as_ref(),
                *transfer,
            )
        })
        .collect();
    Ok(json!({"operations": operations, "next_after": next_after}))
}

/// The stored action under `name`, refusing a different request under the
/// same key.
fn stored_action(
    deployments: &Deployments,
    name: &str,
    principal: &str,
    digest: &str,
) -> Result<Option<(ActionRecord, String)>, ApiError> {
    let Some((bytes, etag)) = deployments.ops.get(name)? else {
        return Ok(None);
    };
    let record: ActionRecord = Operations::parse(&bytes)?;
    if record.schema != SCHEMA || record.principal != principal {
        return Err(state_invalid());
    }
    if record.request_digest != digest {
        return Err(conflict(
            "action_request_conflict",
            "the idempotency key was already used for a different action request",
        ));
    }
    Ok(Some((record, etag)))
}

/// Refuses a verb whose handler is not available now; nothing is persisted.
/// `terminal` is the sealed outcome, if any; `slot` is this operation's
/// reservation, if it holds one.
fn available(
    verb: Verb,
    request: &ActionRequest,
    payload: &Payload,
    terminal: Option<&TerminalOutcome>,
    slot: Option<&Slot>,
) -> Result<(), ApiError> {
    let ended = terminal.is_some();
    match verb {
        Verb::IssueApplicationKey | Verb::ReplaceApplicationKey => {
            if !matches!(payload, Payload::Create { .. })
                || !matches!(terminal, Some(TerminalOutcome::Succeeded { .. }))
            {
                return Err(aca::application_unavailable());
            }
            if verb == Verb::ReplaceApplicationKey && !request.ack_irreversible {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "irreversible_ack_required",
                    "replacing the application key revokes its previous generation and needs ack_irreversible: true",
                ));
            }
            Ok(())
        }
        Verb::Resume if !ended && pins_sets(payload) => Err(pin_scope_unproven()),
        Verb::Resume => Ok(()),
        // A sealed cancellation whose release was lost still holds the slot:
        // a fresh cancel quoting the current tokens completes that release.
        Verb::Cancel if ended && can_finish_cancel(terminal, slot) => Ok(()),
        Verb::Cancel if ended => Err(super::ended()),
        Verb::Cancel => match slot {
            Some(Slot::Reserved { receipt: None, .. }) => Ok(()),
            Some(_) => Err(conflict(
                "retirement_required",
                "the operation already activated its route; retire the tenant instead",
            )),
            // EPIC-005: withdrawn in the same CAS as its reservation; a
            // transfer (DD-009 decision 23(a)) as well.
            None if matches!(
                payload,
                Payload::SetReaders { .. } | Payload::Retire { .. } | Payload::Transfer { .. }
            ) =>
            {
                Ok(())
            }
            None if matches!(payload, Payload::Create { .. }) => Err(unavailable_transition(
                "cancel needs this operation to hold the tenant reservation; resubmit the request to reserve it",
            )),
            None => Err(unavailable_transition(
                "cancel needs this operation to hold the tenant reservation; only its plan-anchored actuator reserves it",
            )),
        },
        Verb::IssueCredentials | Verb::AcknowledgeDelivery | Verb::ReplaceCredentials
            if !matches!(payload, Payload::Create { .. }) =>
        {
            Err(unavailable_transition(
                "credential delivery for a migration needs migration orchestration (EPIC-006)",
            ))
        }
        Verb::ReplaceCredentials if !request.ack_irreversible => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "irreversible_ack_required",
            "replacement irreversibly revokes the unacknowledged credential and needs ack_irreversible: true",
        )),
        Verb::IssueCredentials | Verb::AcknowledgeDelivery | Verb::ReplaceCredentials if ended => {
            Err(super::ended())
        }
        Verb::IssueCredentials | Verb::AcknowledgeDelivery | Verb::ReplaceCredentials => match slot
        {
            Some(Slot::Reserved {
                cancellation_requested: false,
                receipt: None,
                ..
            }) => Ok(()),
            _ => Err(conflict(
                "operation_not_provisionable",
                "credential delivery needs this create to hold an uncancelled, unactivated reservation",
            )),
        },
        Verb::Rollback => Err(unavailable_transition(
            "rollback needs migration orchestration (EPIC-006)",
        )),
        Verb::Release if !request.ack_irreversible => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "irreversible_ack_required",
            "release is irreversible and needs ack_irreversible: true",
        )),
        Verb::Release => Err(unavailable_transition(
            "release needs migration orchestration (EPIC-006)",
        )),
    }
}

/// DD-002: refuses a delivery action the current delivery state settles,
/// before anything is persisted and again before it is applied. An issue
/// needs a recorded seed and no candidate; a replacement or an
/// acknowledgement must quote the current generation and credential ID
/// (a replacement only while it is unacknowledged), and an acknowledgement
/// only a candidate the published view holds live for this tenant and its
/// seeded lineage, so an unpublished one is replaced, never acknowledged.
fn delivery_ready(
    deployments: &Deployments,
    loaded: &Loaded,
    verb: Verb,
    request: &ActionRequest,
    proposed: Option<credentials::GrantOps>,
    now: u64,
) -> Result<(), ApiError> {
    if !matches!(
        verb,
        Verb::IssueCredentials | Verb::AcknowledgeDelivery | Verb::ReplaceCredentials
    ) {
        return Ok(());
    }
    let intent = &loaded.intent;
    let id = &intent.operation_id;
    let seed = recorded_seed(&deployments.ops.journal(id)?).ok_or_else(seed_unrecorded)?;
    let current = deployments.ops.delivery(id)?;
    // This delivery doubles as the installer's Pending validator. Once
    // acknowledged, an incompatible grant can no longer be replaced.
    let installer = matches!(&intent.payload, Payload::Create { archive_target: Some(target), .. }
        if target.deployment_id.is_some())
        && aca::Profile::resolve(loaded)?.installer_body(id).is_some();
    let check_grant = || {
        if installer {
            seed::custody::delivery::check_installer_ops(proposed.ok_or_else(state_invalid)?)?;
        }
        Ok(())
    };
    if verb == Verb::IssueCredentials {
        return match current {
            Some(_) => Err(candidate_recorded()),
            None => check_grant(),
        };
    }
    let Some(delivery) = current.filter(|delivery| {
        Some(delivery.generation) == request.delivery_generation
            && Some(delivery.credential_id.as_str()) == request.credential_id.as_deref()
    }) else {
        return Err(delivery_stale());
    };
    if verb == Verb::ReplaceCredentials {
        return if delivery.acknowledged {
            Err(delivery_stale())
        } else {
            check_grant()
        };
    }
    let (snapshot, _) = deployments.objects.read()?;
    let published = snapshot.records_publication(
        &intent.tenant_id,
        id,
        delivery.generation,
        &delivery.credential_id,
        &delivery.revoked,
    );
    let Some(grant) = snapshot
        .live_grant(&delivery.credential_id, now)
        .filter(|grant| {
            published
                && grant.tenant_id.as_ref() == Some(&intent.tenant_id)
                && grant.lineage == seed.lineage
        })
    else {
        return Err(conflict(
            "credential_view_unpublished",
            "the candidate is not published live for this tenant; replace it instead",
        ));
    };
    if installer && !delivery.acknowledged {
        seed::custody::delivery::check_installer_grant(&snapshot, intent, &grant)?;
    }
    Ok(())
}

/// One generation-bound action (ITEM-004). `private` is set only by the
/// authenticated REST response (DD-002): only there may an action mint a
/// token, which is returned beside the stored result, never inside it.
/// `authority` is the target's coordination store, which only the command
/// line connects: a transfer is cancelled only with it (DD-009 decision
/// 23(a), `transfer_cli_only` before anything is persisted).
#[allow(clippy::too_many_arguments)]
fn act(
    deployments: &Deployments,
    actor: &str,
    operation_id: &str,
    verb: &str,
    request: ActionRequest,
    private: bool,
    authority: Option<&transfer::Authority>,
    now: u64,
) -> Result<(Value, Option<String>), ApiError> {
    let verb = Verb::parse(verb).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "tenant_deployment_action_unknown",
            "no such operation action",
        )
    })?;
    let key = &request.idempotency_key;
    if !text(actor) || !text(key) || key.len() > 256 {
        return Err(invalid("principal and idempotency key are required"));
    }
    if request
        .expected_receipt
        .as_deref()
        .is_some_and(|receipt| !is_hex(receipt, 64))
    {
        return Err(invalid("expected_receipt must be a SHA-256 hex digest"));
    }
    let proposed = delivery_fields(verb, &request, now)?;
    if verb.mints() && !private {
        return Err(unavailable_transition(
            "a credential is delivered only in the authenticated admin HTTPS response",
        ));
    }
    let loaded = load_inputs(deployments, operation_id)?;
    let intent = &loaded.intent;
    // DD-009 decision 23(a): a transfer is cancelled only from the command
    // line, over exactly its target's coordination store.
    let transfer_authority = match (verb, &intent.payload) {
        (Verb::Cancel, Payload::Transfer { target, .. }) => {
            let authority = authority.ok_or_else(transfer::cli_only)?;
            authority.names(target)?;
            Some(authority)
        }
        _ => None,
    };
    let canonical = serde_json::to_vec(&request).map_err(|_| state_invalid())?;
    let mut digested = verb.name().as_bytes().to_vec();
    digested.push(0);
    digested.extend_from_slice(&canonical);
    let digest = sha256_hex(&digested);
    let name = deployments.ops.name(
        operation_id,
        &format!(
            "actions/{}.json",
            sha256_hex(format!("{actor}\0{key}").as_bytes())
        ),
    );
    let etag = match stored_action(deployments, &name, actor, &digest)? {
        Some((
            ActionRecord {
                result: Some(result),
                ..
            },
            _,
        )) => return Ok((result, None)),
        // Accepted but never finished: apply again (every apply is
        // idempotent); the state already moved, so tokens are not checked.
        Some((_, etag)) => etag,
        None => {
            let journal = deployments.ops.journal(operation_id)?;
            let terminal = deployments.ops.terminal(operation_id)?;
            let (snapshot, _) = deployments.objects.read()?;
            let current = tokens(intent, &snapshot, &journal, terminal.as_ref());
            let quoted = Tokens {
                operation_generation: request.expected_operation_generation,
                lifecycle_generation: request.expected_lifecycle_generation,
                receipt: request.expected_receipt.clone(),
            };
            if quoted != current {
                return Err(conflict(
                    "operation_generation_stale",
                    "the operation changed since it was read; read its status again",
                ));
            }
            available(
                verb,
                &request,
                &intent.payload,
                terminal.as_ref().map(|t| &t.outcome),
                holds(&snapshot, intent),
            )?;
            delivery_ready(deployments, &loaded, verb, &request, proposed, now)?;
            if verb.application() {
                application_key::check(&deployments.ops, &snapshot, intent, actor, &request)?;
            }
            // DD-009 decision 23(a): no cancel of a transfer whose T may
            // have been dispatched is persisted.
            if transfer_authority.is_some() && terminal.is_none() {
                transfer::check_cancellable(&deployments.ops, intent)?;
            }
            let record = ActionRecord {
                schema: SCHEMA.to_owned(),
                operation_id: operation_id.to_owned(),
                principal: actor.to_owned(),
                action: verb.name().to_owned(),
                request_digest: digest.clone(),
                accepted_unix_ms: now,
                result: None,
            };
            let bytes = serde_json::to_vec(&record).map_err(|_| state_invalid())?;
            deployments.ops.create(&name, &bytes)?;
            match stored_action(deployments, &name, actor, &digest)?.ok_or_else(indeterminate)? {
                (
                    ActionRecord {
                        result: Some(result),
                        ..
                    },
                    _,
                ) => return Ok((result, None)),
                (_, etag) => etag,
            }
        }
    };
    let mut minted = None;
    let mut delivery = None;
    let mut application = None;
    match verb {
        Verb::Resume => {}
        Verb::IssueApplicationKey | Verb::ReplaceApplicationKey => {
            application = Some(application_key::publish(
                deployments,
                intent,
                actor,
                &request,
                now,
            )?);
        }
        Verb::Cancel if transfer_authority.is_some() => {
            let authority = transfer_authority.ok_or_else(state_invalid)?;
            transfer::cancel(
                &deployments.ops,
                &deployments.objects,
                authority,
                intent,
                now,
            )?;
        }
        Verb::Cancel => {
            match deployments.ops.terminal(operation_id)? {
                Some(Terminal {
                    outcome: TerminalOutcome::Succeeded { .. },
                    ..
                }) => return Err(super::ended()),
                Some(_) => {}
                None => request_cancel(&deployments.ops, &deployments.objects, intent, now)?,
            }
            // Idempotent: completes a release an earlier attempt sealed.
            deployments.ops.release(&deployments.objects, intent, now)?;
        }
        // A re-applied mint is refused by the delivery record, so a lost
        // response is never answered with another token: the administrator
        // replaces it instead.
        Verb::IssueCredentials | Verb::ReplaceCredentials | Verb::AcknowledgeDelivery => {
            delivery_ready(deployments, &loaded, verb, &request, proposed, now)?;
            let (ops, objects) = (&deployments.ops, &deployments.objects);
            let grant = request.grant.as_ref().map(GrantInput::grant);
            match (
                verb,
                grant,
                request.delivery_generation,
                &request.credential_id,
            ) {
                (Verb::IssueCredentials, Some(grant), _, _) => {
                    minted = Some(publish_candidate(ops, objects, intent, &grant, now)?);
                }
                (Verb::ReplaceCredentials, Some(grant), Some(generation), _) => {
                    minted = Some(replace_published_candidate(
                        ops, objects, intent, generation, &grant, now,
                    )?);
                }
                (Verb::AcknowledgeDelivery, None, Some(generation), Some(credential_id)) => {
                    delivery =
                        Some(ops.acknowledge_delivery(operation_id, generation, credential_id)?);
                }
                // `delivery_fields` refused every other shape.
                _ => return Err(state_invalid()),
            }
        }
        // Refused by `available` before any record was written.
        _ => return Err(state_invalid()),
    }
    let mut result = json!({"action": verb.name(), "operation": view(deployments, intent)?});
    // The delivery an action reports is the one it produced, never a later
    // re-read: a minted token is released only beside the exact candidate it
    // was recorded as. The operation view above is read first; `deliver`
    // then re-reads the delivery record and, last, the control state, so the
    // view, the delivery and the token describe one uncancelled publication
    // of this candidate. A concurrent replacement or cancellation before
    // that last read drops the token (the action stays unfinished; a replay
    // is refused, never re-minted); one after it revokes the returned token.
    let mut token = None;
    if let Some(key) = application {
        let observed = &result["operation"]["observed"]["application_key"];
        token = Some(key.deliver(deployments, intent, actor, &request, observed)?);
        result["application_key"] = observed.clone();
    }
    if let Some(minted) = minted {
        let (secret, current) =
            minted.deliver(&deployments.ops, &deployments.objects, intent, now)?;
        token = Some(secret);
        delivery = Some(current);
    }
    if let Some(delivery) = &delivery {
        result["delivery"] = delivery_view(delivery);
    }
    let finished = ActionRecord {
        schema: SCHEMA.to_owned(),
        operation_id: operation_id.to_owned(),
        principal: actor.to_owned(),
        action: verb.name().to_owned(),
        request_digest: digest,
        accepted_unix_ms: now,
        result: Some(result.clone()),
    };
    // Best effort: a lost write only means a replay applies again.
    if let Ok(bytes) = serde_json::to_vec(&finished) {
        let _ = deployments.ops.store.put(&name, &bytes, Cond::Match(&etag));
    }
    Ok((result, token))
}

fn audit_event(log: Option<&audit::Log>, event: Value) -> bool {
    log.is_none_or(|log| log.append(event, false).is_ok())
}

fn accepted_event(actor: &str, accepted: &Accepted) -> Value {
    json!({
        "event": "tenant_deployment_accepted",
        "actor": actor,
        "operation_id": accepted.intent.operation_id,
        "kind": accepted.intent.kind(),
        "tenant_id": accepted.intent.tenant_id,
    })
}

fn reader_approval_event(actor: &str, view: &Value) -> Value {
    json!({
        "event": "tenant_deployment_readers_approved",
        "actor": actor,
        "deployment_id": view["deployment_id"],
        "tenant_id": view["tenant_id"],
        "operation_id": view["operation_id"],
        "generation": view["generation"],
        "reader_profile": view["reader_profile"],
        "scaling_rule": view["scaling_rule"],
    })
}

fn action_event(actor: &str, operation_id: &str, action: &str) -> Value {
    json!({
        "event": "tenant_deployment_action",
        "actor": actor,
        "operation_id": operation_id,
        "action": action,
    })
}

// ------------------------------------------------------------------- REST

fn rest_actor(
    service: &Service,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
) -> Result<String, ApiError> {
    match role {
        Some(Extension(role)) if !service.admin.is_open() => Ok(audit::actor(
            &role,
            principal.as_ref().map(|Extension(principal)| principal),
        )),
        _ => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "admin_auth_required",
            "managed tenant deployments require configured administrator authentication",
        )),
    }
}

fn configured(service: &Service) -> Result<Arc<Deployments>, ApiError> {
    service.tenant_deployments.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "tenant_deployments_not_configured",
            "this server has no managed tenant deployment store",
        )
    })
}

fn record(service: &Service, event: Value) {
    if !audit_event(service.admin.audit_log.as_deref(), event) {
        service
            .metrics
            .audit_failures
            .fetch_add(1, Ordering::Relaxed);
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(crate::server::internal)?
}

/// DD-009 CR-S5-L5: refuses, before any effect, a legacy change to a tenant
/// the published control state marks as a DD-009 managed tenant (409
/// `lifecycle_managed_tenant`), and any legacy change while that state
/// cannot be read. Without tenant deployments there is no control state to
/// read here, and before one is published no tenant can be marked: both
/// allow the change, whose publication `Objects::apply` still checks.
pub(in crate::server) async fn refuse_managed_tenant(
    service: &Service,
    tenant: &str,
) -> Result<(), ApiError> {
    let Some(deployments) = service.tenant_deployments.clone() else {
        return Ok(());
    };
    let tenant = tenant.to_owned();
    blocking(move || match deployments.objects.read_published()? {
        Some((snapshot, _)) => snapshot.refuse_managed(&tenant),
        None => Ok(()),
    })
    .await
}

fn now() -> u64 {
    crate::server::admin::now_ms() as u64
}

async fn submit(
    service: Service,
    actor: String,
    kind: Kind,
    tenant: Option<String>,
    input: Submission,
    reader_trust: bool,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let deployments = configured(&service)?;
    let store = match kind {
        Kind::Create => Some(service.admin.tenants.clone().ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "tenants_disabled",
                "tenants require admin authentication and an admin directory",
            )
        })?),
        _ => None,
    };
    let now = now();
    let accepted = {
        let (deployments, actor) = (deployments.clone(), actor.clone());
        blocking(move || {
            dedicated::check_submission(&deployments, &actor, &input)?;
            if reader_trust {
                check_reader_trust(&deployments, &actor, &input)?;
            }
            accept(&deployments, &actor, kind, tenant.as_deref(), input, now)
        })
        .await?
    };
    let intent = accepted.intent.clone();
    let ended = {
        let (deployments, id) = (deployments.clone(), intent.operation_id.clone());
        blocking(move || deployments.ops.terminal(&id))
            .await?
            .is_some()
    };
    if !ended {
        let tenant = match store {
            // Serialized with the legacy tenant mutations.
            Some(store) => {
                let (log, intent) = (service.admin.audit_log.clone(), intent.clone());
                Some(
                    service
                        .run(move |_db| local_tenant(&store, log.as_deref(), &intent))
                        .await?,
                )
            }
            None => None,
        };
        let (deployments, intent) = (deployments.clone(), intent.clone());
        blocking(move || reserve_for(&deployments, &intent, tenant.as_ref(), now)).await?;
    }
    if !accepted.duplicate {
        record(&service, accepted_event(&actor, &accepted));
    }
    let log = service.admin.audit_log.clone();
    let response = blocking(move || {
        if !ended
            && deployments.auto_seed_installer
            && let Err(error) =
                seed_reserved_installer(&deployments, log.as_deref(), &actor, &intent)
        {
            audit_event(
                log.as_deref(),
                json!({
                    "event":"tenant_writer_auto_seed_failed", "actor":actor,
                    "operation_id":intent.operation_id, "code":error.code,
                }),
            );
            return Err(error);
        }
        let mut response = json!({
            "duplicate": accepted.duplicate,
            "operation": view(&deployments, &intent)?,
        });
        if reader_trust && !ended {
            response["reader_trust"] = installer_reader_trust(&deployments, &intent)?;
        }
        Ok(response)
    })
    .await?;
    let status = if ended {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(response)))
}

#[derive(Deserialize)]
pub(super) struct CreateQuery {
    #[serde(default)]
    reader_trust: bool,
}

pub(super) async fn create(
    State(service): State<Service>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    query: Result<Query<CreateQuery>, QueryRejection>,
    input: Result<Json<dedicated::CreateRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let Query(query) = query.map_err(|_| invalid_query("invalid reader_trust option"))?;
    let input = match body(input)? {
        dedicated::CreateRequest::Explicit(submission) => *submission,
        dedicated::CreateRequest::Dedicated(request) => {
            if query.reader_trust {
                return Err(invalid(
                    "a dedicated profile already binds its first reader",
                ));
            }
            configured(&service)?.dedicated_submission(&actor, request)?
        }
    };
    submit(
        service,
        actor,
        Kind::Create,
        None,
        input,
        query.reader_trust,
    )
    .await
}

pub(super) async fn readers(
    State(service): State<Service>,
    Path(tenant): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<Submission>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    submit(
        service,
        actor,
        Kind::SetReaders,
        Some(tenant),
        body(input)?,
        false,
    )
    .await
}

pub(super) async fn migrate(
    State(service): State<Service>,
    Path(tenant): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<Submission>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    submit(
        service,
        actor,
        Kind::Migrate,
        Some(tenant),
        body(input)?,
        false,
    )
    .await
}

pub(super) async fn retire(
    State(service): State<Service>,
    Path(tenant): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<Submission>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    submit(
        service,
        actor,
        Kind::Retire,
        Some(tenant),
        body(input)?,
        false,
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusQuery {
    #[serde(default)]
    seed_review: bool,
    #[serde(default)]
    writer_review: bool,
    #[serde(default)]
    capacity_review: bool,
    #[serde(default)]
    compute_review: bool,
}

#[derive(Clone, Copy)]
enum StatusReview {
    Seed,
    Writer,
    Capacity,
    Compute,
}

pub(super) async fn operation_status(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    query: Result<Query<StatusQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let Query(query) = query.map_err(|_| invalid_query("invalid operation review option"))?;
    let selected = match (
        query.seed_review,
        query.writer_review,
        query.capacity_review,
        query.compute_review,
    ) {
        (false, false, false, false) => None,
        (true, false, false, false) => Some(StatusReview::Seed),
        (false, true, false, false) => Some(StatusReview::Writer),
        (false, false, true, false) => Some(StatusReview::Capacity),
        (false, false, false, true) => Some(StatusReview::Compute),
        _ => return Err(invalid_query("select only one operation review")),
    };
    let deployments = configured(&service)?;
    blocking(move || {
        let Some(selected) = selected else {
            return Ok(Json(
                json!({"operation": status(&deployments, &operation)?}),
            ));
        };
        let intent = load(&deployments, &operation)?;
        let (_, version) = deployments.ops.read_journal(&operation)?;
        let review = bootstrap_writer::publication_review(&deployments, &intent, &actor, selected)?;
        let status = view(&deployments, &intent)?;
        let (field, stale) = match selected {
            StatusReview::Seed => ("seed_review", "seed_review_stale"),
            StatusReview::Writer => ("writer_review", "writer_review_stale"),
            StatusReview::Capacity => ("capacity_review", "capacity_review_stale"),
            StatusReview::Compute => ("compute_review", "compute_review_stale"),
        };
        if version.is_none() || deployments.ops.read_journal(&operation)?.1 != version {
            return Err(conflict(
                stale,
                "the journal changed during operation review",
            ));
        }
        Ok(Json(json!({"operation": status, (field): review})))
    })
    .await
}

/// ITEM-023: the query of `GET /v1/admin/tenant-deployment-operations`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListQuery {
    after: Option<String>,
    limit: Option<String>,
}

const DEFAULT_LIST_LIMIT: usize = 50;
const MAX_LIST_LIMIT: usize = 100;

fn invalid_query(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_query", message)
}

/// ITEM-023: pages of the redacted status of the recorded operations; it is
/// read-only, so it records no audit event, like [`operation_status`].
pub(super) async fn operation_list(
    State(service): State<Service>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    rest_actor(&service, role, principal)?;
    let deployments = configured(&service)?;
    let Query(query) = query.map_err(|_| invalid_query("invalid query parameters"))?;
    let limit = match query.limit.as_deref() {
        None => DEFAULT_LIST_LIMIT,
        // Canonical decimal only: no sign, space or leading zero.
        Some(text) => text
            .parse()
            .ok()
            .filter(|limit| (1..=MAX_LIST_LIMIT).contains(limit) && limit.to_string() == text)
            .ok_or_else(|| {
                invalid_query(format!(
                    "limit must be a decimal integer from 1 to {MAX_LIST_LIMIT}"
                ))
            })?,
    };
    let cursor = query
        .after
        .as_deref()
        .map(OperationCursor::parse)
        .transpose()
        .map_err(|_| invalid_query("after must be an operation ID or opaque cursor"))?;
    let page = blocking(move || list(&deployments, cursor.as_ref(), limit)).await?;
    Ok(Json(page))
}

pub(super) async fn operation_action(
    State(service): State<Service>,
    Path((operation, action)): Path<(String, String)>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    headers: axum::http::HeaderMap,
    input: Result<Json<ActionRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    // DD-002: a minted secret travels only over HTTPS, as the account
    // layer proves it: native TLS, or `VLITE_TRUSTED_PROXY=1` with the
    // proxy's own `X-Forwarded-Proto: https`. Refused before anything is
    // minted or persisted; no accounts, no proof.
    let secure = service
        .admin
        .users
        .as_ref()
        .is_some_and(|accounts| accounts.secure_request(&headers));
    if !secure && Verb::parse(&action).is_some_and(Verb::mints) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "insecure_transport",
            "credentials are delivered only over HTTPS: native TLS, or VLITE_TRUSTED_PROXY=1 with X-Forwarded-Proto: https",
        ));
    }
    let input = body(input)?;
    let deployments = configured(&service)?;
    let (mut result, token) = {
        let (actor, operation, action) = (actor.clone(), operation.clone(), action.clone());
        blocking(move || {
            act(
                &deployments,
                &actor,
                &operation,
                &action,
                input,
                secure,
                None,
                now(),
            )
        })
        .await?
    };
    record(&service, action_event(&actor, &operation, &action));
    // DD-002: the only copy of a minted secret, in this no-store response.
    if let Some(token) = token {
        result["token"] = Value::String(token);
    }
    Ok(Json(result))
}

/// Prepare the first reader submission without recording it or approving the fleet.
pub(super) async fn operation_reader_plan(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<reader_inputs::FirstReader>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let reader = body(input)?;
    let deployments = configured(&service)?;
    blocking(move || {
        bootstrap_writer::reader_plan(&deployments, &operation, &actor, reader).map(Json)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReaderApproval {
    reader: reader_inputs::FirstReader,
    reader_operation_id: String,
    writer_projection_sha256: String,
    approval_draft: archive_target::ApprovalRequest,
}

pub(super) async fn operation_approve_readers(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<ReaderApproval>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let input = body(input)?;
    let deployments = configured(&service)?;
    let (view, new) = {
        let actor = actor.clone();
        blocking(move || bootstrap_writer::approve_readers(&deployments, &operation, &actor, input))
            .await?
    };
    if new {
        record(&service, reader_approval_event(&actor, &view));
    }
    Ok(Json(json!({"reader_approval":view})))
}

/// The writer and validator a `ready` names; every store and trust file
/// comes from the server's own configuration.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadyRequest {
    writer_app: String,
    validator: String,
}

/// ITEM-010: prove the bound writer's readiness, never activate it. Files
/// can publish Pending, installed can renew it, successor only observes it.
pub(super) async fn operation_ready(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<ReadyRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let input = body(input)?;
    let deployments = configured(&service)?;
    super::ready::request_valid(&operation, &input.writer_app, &input.validator)
        .map_err(invalid)?;
    let Some((control, config)) = deployments.ready.clone() else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "tenant_deployments_ready_not_configured",
            "this server's tenant deployments file has no ready configuration",
        ));
    };
    let result = {
        let operation = operation.clone();
        blocking(move || {
            let client_id = || {
                cloud_recovery::target_client_id(&control.target_file).map_err(|error| {
                    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.code, error.message)
                })
            };
            match &config {
                super::ready::Config::Files(files) => super::ready::ready(
                    &deployments.ops,
                    &control,
                    &operation,
                    &input.writer_app,
                    &input.validator,
                    files,
                    client_id()?,
                    deployments.handoff.as_ref(),
                    deployments.custody().ok().as_ref(),
                ),
                super::ready::Config::Installed => super::ready::installed(
                    &deployments,
                    &operation,
                    &input.writer_app,
                    &input.validator,
                    client_id()?,
                    |target| cloud_backup::azure::connect(target, None),
                ),
                super::ready::Config::Successor => {
                    bootstrap_writer::ready(&deployments, &operation, &input)
                }
            }
        })
        .await?
    };
    record(&service, action_event(&actor, &operation, "ready"));
    Ok(Json(result))
}

/// The deployment whose linked create a writer route stages.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriterRequest {
    deployment_id: String,
}

/// `seed-writer` and `deliver-writer-key` in process: the same work as the
/// CLI verbs, under the admin directory this serving process already holds
/// locked, so no second process (and no restart) is needed. The
/// deployment must link exactly the path's create; the actor audited is
/// the authenticated administrator.
async fn writer_stage(
    service: Service,
    operation: String,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<WriterRequest>, JsonRejection>,
    stage: &'static str,
) -> Result<Json<Value>, ApiError> {
    let actor = rest_actor(&service, role, principal)?;
    let input = body(input)?;
    let deployments = configured(&service)?;
    let log = service.admin.audit_log.clone();
    let (audited, path) = (actor.clone(), operation.clone());
    let result = blocking(move || {
        let (log, deployment) = (log.as_deref(), input.deployment_id.as_str());
        if stage == "seed-writer" {
            return seed_writer(&deployments, log, &actor, deployment, Some(&operation));
        }
        let client_id = deployments.client_id()?;
        deliver_writer_key(
            &deployments,
            log,
            &actor,
            deployment,
            Some(&operation),
            client_id,
            None,
        )
    })
    .await?;
    record(&service, action_event(&audited, &path, stage));
    Ok(Json(result))
}

/// `POST .../{operation}/seed-writer` ([`writer_stage`]).
pub(super) async fn operation_seed_writer(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<WriterRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    writer_stage(service, operation, role, principal, input, "seed-writer").await
}

/// `POST .../{operation}/deliver-writer-key` ([`writer_stage`]).
pub(super) async fn operation_deliver_writer_key(
    State(service): State<Service>,
    Path(operation): Path<String>,
    role: Option<Extension<Role>>,
    principal: Option<Extension<users::Principal>>,
    input: Result<Json<WriterRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    writer_stage(
        service,
        operation,
        role,
        principal,
        input,
        "deliver-writer-key",
    )
    .await
}

// -------------------------------------------------------------------- CLI

const USAGE: &str = "vlite-server tenant-deployment <create|readers|migrate|retire> --request-file <file> [--tenant <id>] | transfer-report --tenant <id> | transfer --tenant <id> --request-file <file> | campaign-binding --tenant <id> | transfer-stage --operation <id> | d9-accept --tenant <id> --request <n> | app-names --key <key> --labels <label,...> [--principal <actor>] | seed-install --operation <id> | status --operation <id> | ready --operation <id> --writer-app <container app resource id> --gateway-trust-file <file> --validator <credential id> --authority-target-file <file> [--authority-shared-key-file <file>] [--validator-signer-file <file>] | archive-target --deployment <id> | deliver-writer-key --deployment <id> | seed-writer --deployment <id> | bootstrap-writer --operation <id> --request-file <file> | approve-readers --request-file <file> | work [--operation <id>] [--aca-job <job resource id>] | <resume|cancel|acknowledge-delivery|replace-credentials|rollback|release> --operation <id> --request-file <file> (issue-credentials and replace-credentials only over the admin HTTPS API); transfer-report, transfer, campaign-binding, transfer-stage, d9-accept, and the work and cancel of a transfer also take --authority-target-file <file> [--authority-shared-key-file <file>] naming the target's coordination store; the work of a transfer also takes the flags of a staged suffix run, all together: --suffix-attempt <id> --suffix-fence <n> --campaign-binding-file <file> --evidence-target-file <file> [--evidence-shared-key-file <file>] --c4-foundation-file <file> --c4-live-file <file> --successor-route-file <file>; in a drv job (DD-009 W6), transfer, transfer-stage and the work of a transfer take --request <n> (one digit) with --tenant <id> --evidence-target-file <file> [--evidence-shared-key-file <file>] in place of --request-file or --operation, and read request <n> from that store; the staged work of a transfer takes --suffix-request <n> with the same flags in place of --operation and the suffix flags, and reads its stage, campaign binding, C4 pair and successor route through request <n>; d9-accept also takes --evidence-target-file <file> [--evidence-shared-key-file <file>], reads request <n> (one digit) from that store, and prints one line first, vlite.dd009-d9-accepted/1 or vlite.dd009-d9-refused/1; app-names is offline and prints the operation ID of a create under that key (by default the command line's own) with the operation-bound names its profile must give each labelled owned app and its seed key reference; seed-install is the fixed verb of the generated installer init container only: it verifies the delivered bundle with VLITE_ENCRYPTION_KEY_HEX and places its seed create-only at the writer's /data/vectors.vlite (Linux only; no admin directory); bootstrap-writer irreversibly selects a disposable rehearsal, not a deployment (managed control identity only, no --shared-key-file); deliver-writer-key creates the deployment's linked writer once with its retained seed key as an ACA secret (and, when its profile carries the generated seed installer, the published seed as an install bundle secret), only through an operation-bound adapter inside a live-proven isolation boundary, and an unknown outcome is only read back; seed-writer seeds the deployment's linked encrypted create under the locked admin directory and publishes it to the writer destination its profile configures, which deliver-writer-key requires first (while a server holds the admin directory, both run in process through its admin routes POST /v1/admin/tenant-deployment-operations/<operation>/seed-writer and /deliver-writer-key instead); ready publishes only the create's pending validation admission, proves its bound writer's readiness (an encrypted create's only on the key deliver-writer-key delivered for its published seed) and prints the proof with its activation refused until a clock proof exists; every other verb also takes --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]";

/// DD-009 E7 item 0 amendment 3 P3: the flags of a staged suffix run of
/// one transfer's `work`, with CR-I8-2's `--successor-route-file`. All but
/// the last are required together.
const SUFFIX: [&str; 8] = [
    "--suffix-attempt",
    "--suffix-fence",
    "--campaign-binding-file",
    "--evidence-target-file",
    "--c4-foundation-file",
    "--c4-live-file",
    "--successor-route-file",
    "--evidence-shared-key-file",
];

/// What `work`'s suffix flags name ([`SUFFIX`]): the claim `transfer-stage`
/// printed, in its grammar, and the invocation's own files.
struct SuffixFlags {
    claim: transfer::StagedClaim,
    campaign_binding: PathBuf,
    evidence_target: PathBuf,
    evidence_key: Option<PathBuf>,
    c4_foundation: PathBuf,
    c4_live: PathBuf,
    successor_route: PathBuf,
}

impl SuffixFlags {
    /// The staged run of the work whose control target is `control_target`,
    /// with the control-state object `object` and the explicit key file
    /// `control_key`, and whose authority target and key are `authority`.
    fn staged(
        self,
        control_target: &std::path::Path,
        object: &str,
        control_key: Option<PathBuf>,
        (authority_target, authority_key): &(PathBuf, Option<PathBuf>),
    ) -> super::suffix_context::StagedSuffix {
        super::suffix_context::StagedSuffix {
            claim: self.claim,
            control_target: control_target.to_owned(),
            control_key,
            object: object.to_owned(),
            authority_target: authority_target.clone(),
            authority_key: authority_key.clone(),
            campaign_binding: self.campaign_binding,
            evidence_target: self.evidence_target,
            evidence_key: self.evidence_key,
            c4_foundation: self.c4_foundation,
            c4_live: self.c4_live,
            successor_route: self.successor_route,
        }
    }
}

/// `work`'s suffix flags, taken from `values`: `None` without any, else
/// all the required ones, with `--suffix-attempt` in the live packet's
/// grammar and `--suffix-fence` a positive safe integer, as
/// `transfer-stage` prints them. Errors never echo a value.
fn suffix_flags(
    values: &mut std::collections::BTreeMap<&'static str, OsString>,
    usage: &dyn Fn(&str) -> String,
) -> Result<Option<SuffixFlags>, String> {
    use crate::server::gateway_mode::utf8;
    let mut given = SUFFIX.map(|name| values.remove(name));
    if given.iter().all(Option::is_none) {
        return Ok(None);
    }
    if let Some(name) = SUFFIX[..7]
        .iter()
        .zip(&given)
        .find_map(|(name, value)| value.is_none().then_some(name))
    {
        return Err(usage(&format!("{name} is required with the suffix flags")));
    }
    let mut take = |index: usize| given[index].take().unwrap_or_default();
    let attempt = utf8(SUFFIX[0], take(0))?;
    if !super::campaign_binding::stage_id(&attempt) {
        return Err(usage(
            "--suffix-attempt must be 1 to 128 characters of A-Z, a-z, 0-9, '.', '_' and '-'",
        ));
    }
    let fence = super::campaign_binding::stage_fence(&utf8(SUFFIX[1], take(1))?)
        .ok_or_else(|| usage("--suffix-fence must be a positive safe integer"))?;
    Ok(Some(SuffixFlags {
        claim: transfer::StagedClaim { attempt, fence },
        campaign_binding: PathBuf::from(take(2)),
        evidence_target: PathBuf::from(take(3)),
        c4_foundation: PathBuf::from(take(4)),
        c4_live: PathBuf::from(take(5)),
        successor_route: PathBuf::from(take(6)),
        evidence_key: given[7].take().map(PathBuf::from),
    }))
}

/// Bound for a request file: the operation records' own bound.
fn read_request(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("invalid_arguments: --request-file: {}", error.kind()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("invalid_arguments: --request-file is too large".to_owned());
    }
    Ok(bytes)
}

/// W6: `--request`'s `n`, exactly one ASCII digit (the addendum's
/// section A).
fn request_n(value: &OsString) -> Option<u64> {
    match value.to_str().map(str::as_bytes) {
        Some(&[digit]) if digit.is_ascii_digit() => Some(u64::from(digit - b'0')),
        _ => None,
    }
}

/// W6: a request flag's args: the flag (`--request`, or `--suffix-request`
/// for the staged run), its `n`, `--tenant`, and the evidence target file
/// and key file.
struct DrvArgs {
    flag: &'static str,
    n: u64,
    tenant: String,
    evidence: (PathBuf, Option<PathBuf>),
}

/// W6: request `n` of `tenant`, to be read through the evidence pair this
/// connects from `--evidence-target-file`'s one read and only
/// `--evidence-shared-key-file` ([`super::trusted_invocation::evidence_pair`]).
/// No object is read here.
fn drv_request_of(
    DrvArgs {
        n,
        tenant,
        evidence: (target, key),
        ..
    }: DrvArgs,
) -> Result<DrvRequest, String> {
    let (evidence, prefix) = super::trusted_invocation::evidence_pair(&target, key.as_deref())
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    Ok(DrvRequest {
        tenant,
        n,
        evidence,
        prefix,
    })
}

/// What one command line asks for, after its flags are read.
pub(super) enum Command {
    Submit {
        kind: Kind,
        tenant: Option<String>,
        request: Vec<u8>,
    },
    Status {
        operation: String,
    },
    /// ITEM-010: the production readiness of a create's bound writer
    /// ([`super::ready::ready`]); publishes only the pending validation
    /// admission and reports activation refused without a clock proof.
    Ready {
        operation: String,
        writer_app: String,
        validator: String,
        files: super::ready::Files,
        client_id: Option<String>,
        /// The control target, set once the command line is fully parsed.
        control: Option<control_state::Source>,
    },
    /// The writer archive target of the create linked to an HA deployment
    /// ([`super::archive_target::writer_secret_with_custody`]); read-only, unaudited.
    ArchiveTarget {
        deployment: String,
    },
    /// The one value-bearing create of the writer linked to an HA
    /// deployment, through the isolation-bound production transport
    /// ([`super::seed::custody::delivery::deliver`],
    /// [`super::worker::delivery_arm`]); audited when dispatched.
    DeliverWriterKey {
        deployment: String,
        client_id: Option<String>,
    },
    /// The seed of an HA deployment's linked encrypted create, staged under
    /// the locked admin directory and published to its configured writer
    /// destination ([`super::seed::seed_writer`]); audited when published.
    SeedWriter {
        deployment: String,
    },
    /// Offline, irreversible selection of the encrypted disposable path.
    BootstrapWriter {
        operation: String,
        request: Vec<u8>,
        controller: Option<String>,
    },
    /// The administrator's create-only approval of one exact reader input
    /// pair for an HA deployment's linked create and generation
    /// ([`super::archive_target::approve_readers`]); audited when new.
    ApproveReaders {
        request: Vec<u8>,
    },
    Act {
        operation: String,
        verb: String,
        request: Vec<u8>,
    },
    /// ITEM-022: one control-worker attempt ([`super::worker`]).
    Work {
        operation: Option<String>,
        attempt: String,
        /// Set when connecting the operation store, for ARM and enrollment.
        client_id: Option<String>,
        /// The locked admin directory holding the operator's preflight
        /// record ([`super::aca::preflight_evidence`]); none refuses
        /// preflight.
        preflight: Option<Arc<(PathBuf, ControlStateLock)>>,
    },
    /// DD-009 decision 23(a): the loss report of the target's authority
    /// ([`transfer::report`]); read-only, unaudited.
    TransferReport {
        tenant: String,
        authority: transfer::Authority,
    },
    /// DD-009 decision 23(a): a transfer request, checked against the
    /// target's authority before it is accepted, then reserved and bound.
    /// Its bytes are `--request-file`'s, or (W6) those its `xfer` request
    /// references.
    Transfer {
        tenant: String,
        request: RequestSource,
        authority: transfer::Authority,
    },
    /// DD-009 decision 23(a): the `work` of one transfer, over its target's
    /// coordination store ([`work_transfer`]), as `work` names it.
    TransferWork {
        work: TransferWorkSource,
        attempt: String,
        authority: transfer::Authority,
    },
    /// DD-009 decision 23(a): `cancel` of a transfer, over its target's
    /// coordination store ([`transfer::cancel`]).
    TransferCancel {
        operation: String,
        request: Vec<u8>,
        authority: transfer::Authority,
    },
    /// DD-009 E7 item 0 amendment 2: the S8 campaign binding's product half
    /// and WP-B1's seed authorization, as two stdout lines
    /// ([`super::campaign_binding`]); read-only, unaudited.
    CampaignBinding {
        tenant: String,
        control_target: PathBuf,
        authority_target: PathBuf,
        authority_key: Option<PathBuf>,
    },
    /// DD-009 E7 item 0 amendment 3 P3: the suffix-live stage of a transfer
    /// as one stdout line, naming the fresh `attempt` the next `work` run
    /// claims ([`super::campaign_binding::transfer_stage_verb`]); read-only,
    /// unaudited. W6: a `stage` request may name the operation, and its
    /// single-use marker is then the verb's only write.
    TransferStage {
        operation: OperationSource,
        attempt: String,
        authority: transfer::Authority,
    },
}

/// DD-009 decision 41 W6: one request of a post-checkpoint drv step,
/// `--request <n>`, read through the evidence pair the verb connected from
/// `--evidence-target-file` (the section 1.8 addendum, sections A and E).
pub(super) struct DrvRequest {
    /// `--tenant`, fixed in the job template: the request's `tenant_id`.
    pub tenant: String,
    /// `--request`'s `n`.
    pub n: u64,
    /// The evidence store, and its scope prefix.
    pub evidence: Arc<dyn ObjectStore>,
    pub prefix: String,
}

impl DrvRequest {
    /// What this request must be for `step`: its tenant, step and `n`. The
    /// binding-less steps check `run_id` and `binding_digest` for form
    /// only (residual R-W6-1).
    fn expected<'a>(&'a self, step: &'a str) -> drv_request::Expected<'a> {
        drv_request::Expected {
            run_id: None,
            tenant_id: &self.tenant,
            binding_digest: None,
            step,
            n: self.n,
        }
    }
}

/// `transfer`'s request bytes: `--request-file`'s, or W6's `xfer` request.
pub(super) enum RequestSource {
    File(Vec<u8>),
    Drv(DrvRequest),
}

/// What names `transfer-stage`'s operation: `--operation`, or W6's `stage`
/// request.
pub(super) enum OperationSource {
    Flag(String),
    Drv(DrvRequest),
}

/// What a transfer's `work` runs:
/// - the transfer `--operation` names: unstaged, or with `suffix` (the
///   suffix flags) a staged suffix run (DD-009 E7 item 0 amendment 3 P3);
/// - (W6) the transfer a `work` request names, unstaged (steps 1-6 and T);
/// - (W6) the staged suffix run a `suffix` request names.
pub(super) enum TransferWorkSource {
    Operation {
        operation: String,
        suffix: Option<Box<super::suffix_context::StagedSuffix>>,
    },
    Drv(DrvRequest),
    Suffix(Box<super::suffix_context::RequestedSuffix>),
}

/// W6: consumes `request`'s single-use marker under the operation records'
/// root `{prefix}/`, where d9-accept consumes its own (P6), and returns
/// nothing else.
fn consume_request<V>(ops: &Operations, request: &drv_request::Request<V>) -> Result<(), ApiError> {
    drv_request::consume(ops.store.as_ref(), &format!("{}/", ops.prefix), request).map(drop)
}

/// W6: the operation a `step` request (`work` or `stage`) names, once these
/// checks pass, each a read, and its single-use marker is written:
/// - the request is `--tenant`'s, at its step and `n` (P6's `read`);
/// - its operation exists and is `--tenant`'s (the addendum's section D).
///
/// The marker precedes the verb's first write (section E), so a refused
/// request spends no `n`.
fn requested_operation(ops: &Operations, drv: &DrvRequest, step: &str) -> Result<String, ApiError> {
    let request = drv_request::read::<drv_request::OperationValues>(
        drv.evidence.as_ref(),
        &drv.prefix,
        &drv.expected(step),
    )?;
    if ops.load(&request.values.operation_id)?.intent.tenant_id != drv.tenant {
        return Err(drv_request::mismatch(step, drv.n, "the operation's tenant"));
    }
    consume_request(ops, &request)?;
    Ok(request.values.operation_id)
}

const CLI_ACTOR: &str = "cli:tenant-deployment";

/// ITEM-022: one control-worker invocation ([`super::worker::work`]) with
/// its outcome audited. ITEM-024: it first releases every sealed
/// cancellation whose release failed ([`super::worker::release_cancelled`]),
/// auditing each and listing it in `releases_recovered`; if that sweep
/// fails, no operation is attempted. Idle when nothing can be claimed; an
/// attempt that did not provision is an error whose message names the
/// operation, the attempt and the outcome (`blocked`, `failed` or
/// `unknown`). DD-009 decision 23(a): a transfer is refused here
/// (`transfer_cli_only`): its work needs its target's coordination store
/// ([`work_with`]).
pub(super) fn work(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    proofs: &super::worker::Proofs,
    adapter: &super::worker::Adapter<'_>,
    operation: Option<&str>,
    attempt: &str,
    now: u64,
) -> Result<Value, ApiError> {
    work_with(
        deployments,
        log,
        proofs,
        adapter,
        operation,
        None,
        attempt,
        &transfer::Unqualified,
        now,
        &mut Worked::default(),
    )
}

/// [`work`], where `authority` is the coordination store of the target of
/// the transfer `operation` (DD-009 decision 23(a)): the work of a transfer
/// needs it and runs [`work_transfer`], and it serves nothing else. A
/// transfer's suffix runs with `runner` (slice E): production passes
/// [`transfer::Unqualified`] (ruling D9). `worked` receives what the work
/// of a transfer did, as far as it got.
#[allow(clippy::too_many_arguments)]
fn work_with(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    proofs: &super::worker::Proofs,
    adapter: &super::worker::Adapter<'_>,
    operation: Option<&str>,
    authority: Option<&transfer::Authority>,
    attempt: &str,
    runner: &dyn transfer::SuffixRunner,
    now: u64,
    worked: &mut Worked,
) -> Result<Value, ApiError> {
    // A malformed ID is refused before any store request, sweep included.
    if operation.is_some_and(|id| !is_hex(id, 32)) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "operation_not_found",
            "no such operation",
        ));
    }
    let mut recovered = Vec::new();
    let swept =
        super::worker::release_cancelled(&deployments.objects, &deployments.ops, now, |intent| {
            let recorded = log.is_some()
                && audit_event(
                    log,
                    json!({
                        "event": "tenant_deployment_release_recovered",
                        "actor": CLI_ACTOR,
                        "operation_id": intent.operation_id,
                        "tenant_id": intent.tenant_id,
                        "attempt": attempt,
                    }),
                );
            recovered
                .push(json!({"operation_id": intent.operation_id, "audit_recorded": recorded}));
        });
    let first = |recovered: &[Value]| match recovered.is_empty() {
        true => String::new(),
        false => format!("; releases recovered first: {}", json!(recovered)),
    };
    if let Err(mut error) = swept {
        error.message = format!(
            "{}{}; no operation was attempted",
            error.message,
            first(&recovered)
        );
        return Err(error);
    }
    // DD-009 decision 23(a): a transfer works only over its target's
    // coordination store, and that store serves only a transfer.
    let decorate = |mut error: ApiError| {
        error.message = format!("{}{}", error.message, first(&recovered));
        error
    };
    if let Some(id) = operation {
        let intent = deployments.ops.load(id).map_err(decorate)?.intent;
        match (intent.kind() == Kind::Transfer, authority) {
            (true, Some(authority)) => {
                return work_transfer(
                    deployments,
                    log,
                    &intent,
                    authority,
                    attempt,
                    runner,
                    &recovered,
                    now,
                    worked,
                )
                .map_err(decorate);
            }
            (true, None) => return Err(decorate(transfer::cli_only())),
            (false, Some(_)) => return Err(decorate(not_a_transfer())),
            (false, None) => {}
        }
    } else if authority.is_some() {
        return Err(decorate(not_a_transfer()));
    }
    let Some(done) = super::worker::work(
        &deployments.objects,
        &deployments.ops,
        proofs,
        adapter,
        operation,
        attempt,
        now,
    )
    .map_err(|mut error| {
        error.message = format!("{}{}", error.message, first(&recovered));
        error
    })?
    else {
        return Ok(json!({"outcome": "idle", "releases_recovered": recovered}));
    };
    let (id, outcome) = (&done.intent.operation_id, done.outcome.as_str());
    let mut event = json!({
        "event": "tenant_deployment_attempt",
        "actor": CLI_ACTOR,
        "operation_id": id,
        "attempt": attempt,
        "outcome": outcome,
    });
    if let Some(error) = &done.error {
        event["code"] = json!(error.code);
    }
    let recorded = audit_event(log, event);
    match done.error {
        None => Ok(json!({
            "outcome": outcome,
            "operation_id": id,
            "attempt": attempt,
            "audit_recorded": recorded,
            // A failed readback must not mask the recorded outcome.
            "operation": view(deployments, &done.intent).ok(),
            "releases_recovered": recovered,
        })),
        Some(mut error) => {
            let unrecorded = if recorded {
                ""
            } else {
                "; the audit event was not recorded"
            };
            error.message = format!(
                "{}; operation {id}, attempt {attempt}, outcome {outcome}{unrecorded}{}",
                error.message,
                first(&recovered)
            );
            Err(error)
        }
    }
}

fn not_a_transfer() -> ApiError {
    invalid("--authority-target-file applies only to the work of one transfer (--operation)")
}

/// What one `work` of a transfer left behind once T landed: its phase-two
/// operation, T's epoch and receipt, whether the operation journal records
/// T, whether the transfer ended (DD-009 decision 28), and why its suffix,
/// if this work ran it, is pending (slice E).
#[derive(Clone)]
struct LandedT {
    phase_two_id: String,
    epoch: u64,
    receipt: String,
    journaled: bool,
    ended: bool,
    pending: Option<&'static str>,
}

impl LandedT {
    fn of(found: &transfer::TransferLanded, journaled: bool) -> Self {
        Self {
            phase_two_id: found.phase_two_id().to_owned(),
            epoch: found.epoch(),
            receipt: found.receipt().to_owned(),
            journaled,
            ended: false,
            pending: None,
        }
    }
}

/// DD-009 decision 41 amendment A: the first stdout line of `work`'s drv
/// forms (`--request`, `--suffix-request`), which is also its JSON's
/// `schema`.
pub(super) const DRV_WORK_MARKER: &str = "vlite.dd009-drv-work/1";

/// What one `work` of a transfer did, as far as it got: the operation its
/// run named ([`transfer_work`]), and once it worked that operation
/// ([`work_transfer`]), its tenant, its outcome and where T stands.
#[derive(Default)]
struct Worked {
    operation_id: Option<String>,
    tenant_id: Option<String>,
    outcome: Option<&'static str>,
    landed: Option<LandedT>,
}

/// [`DRV_WORK_MARKER`]'s JSON. One member set on every outcome: a member
/// the run did not reach is null, so a refusal before the operation is
/// named carries only its `code`. `code` is null exactly when the verb
/// succeeds (exit 0); a routed transfer's `qualification_missing` after T
/// landed carries `code`, `outcome` `transferred` and `transfer`.
#[derive(Serialize)]
struct WorkLine<'a> {
    attempt: Option<&'a str>,
    code: Option<&'a str>,
    operation_id: Option<&'a str>,
    outcome: Option<&'static str>,
    schema: &'static str,
    tenant_id: Option<&'a str>,
    transfer: Option<TransferLine<'a>>,
}

/// Where T stands, once it landed ([`LandedT`]).
#[derive(Serialize)]
struct TransferLine<'a> {
    ended: bool,
    epoch: u64,
    journal_recorded: bool,
    phase_two_operation_id: &'a str,
    receipt_digest: &'a str,
    suffix_pending: Option<&'static str>,
}

impl<'a> WorkLine<'a> {
    /// The line of `worked`, run as `attempt`, refused with `code` or not.
    /// The attempt is named once the operation is.
    fn of(worked: &'a Worked, attempt: &'a str, code: Option<&'a str>) -> Self {
        Self {
            attempt: worked.operation_id.as_ref().map(|_| attempt),
            code,
            operation_id: worked.operation_id.as_deref(),
            outcome: worked.outcome,
            schema: DRV_WORK_MARKER,
            tenant_id: worked.tenant_id.as_deref(),
            transfer: worked.landed.as_ref().map(|t| TransferLine {
                ended: t.ended,
                epoch: t.epoch,
                journal_recorded: t.journaled,
                phase_two_operation_id: &t.phase_two_id,
                receipt_digest: &t.receipt,
                suffix_pending: t.pending,
            }),
        }
    }
}

/// The outcome a transfer's `work` reports when T did not land in it, from
/// its phase-two `stage` read after the attempt stopped (review 69104bc4
/// F2). `blocked` needs a read showing no dispatch and, read after it,
/// proof that no T can follow ([`transfer::no_t_follows`]): a pre-dispatch
/// sample alone proves nothing while the claimant may still act. Anything
/// dispatched, unreadable or unproven is `unknown`.
fn outcome_of(stage: Result<Stage, ApiError>, no_t_follows: impl FnOnce() -> bool) -> &'static str {
    match stage {
        Ok(Stage::Landed { .. }) => "transferred",
        Ok(Stage::Absent | Stage::NotDispatched) => {
            if no_t_follows() {
                "blocked"
            } else {
                "unknown"
            }
        }
        Ok(Stage::Dispatched) | Err(_) => "unknown",
    }
}

/// DD-009 decision 23(a): `work` on a transfer. One invocation runs the
/// lifecycle entry point as actuator `attempt` ([`transfer::work`]: steps
/// 1-6 to T, then the guard handoff), then journals T with its receipt
/// ([`transfer::record`]). Decision 28: a headless transfer (T moved a
/// record with no head) of a never-routed tenant then ends
/// ([`transfer::end`]: seals `Transferred`, releases the guard, then the
/// slot). Any other transfer runs its suffix with `runner` (slice E,
/// [`transfer::suffix`]): production runs none yet and refuses
/// (`qualification_missing`, ruling D9) with the slot held; elsewhere the
/// suffix is claimed and run, and a completed one ends the transfer
/// (sealed `Succeeded`, the guard, then the slot) while a pending one keeps
/// custody. Where a suffix may run, a transfer whose T landed resumes it
/// by any attempt, with no step 1-6 and no T ([`transfer::resumable`],
/// ruling D1 C). A headless transfer whose T landed and is journaled but
/// whose end was interrupted is ended first, by any attempt, with no claim
/// and no T ([`transfer::finishable`]); so is a transfer whose suffix
/// sealed it (slice E6, [`transfer::finish_suffix`]: the guard, then the
/// slot). T stands whatever fails after it; anything left undone keeps the
/// slot held and refuses. The outcome names where T
/// stands after the attempt, read from the transfer's phase two, and is
/// audited ([`outcome_of`]): `transferred` (T landed and is sealed),
/// `blocked` (T was not dispatched and none can follow) or `unknown`
/// (dispatched and unsettled, unreadable, or not dispatched while another
/// attempt may still dispatch it). A refusal names the operation, the
/// attempt and that outcome.
#[allow(clippy::too_many_arguments)]
fn work_transfer(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    intent: &Intent,
    authority: &transfer::Authority,
    attempt: &str,
    runner: &dyn transfer::SuffixRunner,
    recovered: &[Value],
    now: u64,
    worked: &mut Worked,
) -> Result<Value, ApiError> {
    let id = &intent.operation_id;
    let (ops, objects) = (&deployments.ops, &deployments.objects);
    let mut landed: Option<LandedT> = None;
    let mut steps = || -> Result<(), ApiError> {
        // DD-009 slice E, E6: a transfer whose suffix sealed it is finished
        // by any attempt, with no claim and no T (`transfer::finish_suffix`:
        // the terminal, the guard, then the slot).
        if ops.suffix_closed(id)? {
            let found = transfer::landed(ops, intent)?.ok_or_else(state_invalid)?;
            let journaled = transfer::journaled(intent, &ops.journal(id)?, found.receipt())?;
            let t = landed.insert(LandedT::of(&found, journaled));
            transfer::finish_suffix(ops, objects, authority, intent, now)?;
            t.ended = true;
            return Ok(());
        }
        if let Some(found) = transfer::finishable(ops, objects, intent)? {
            let t = landed.insert(LandedT::of(&found, true));
            transfer::end(ops, objects, authority, intent, now)?;
            t.ended = true;
            return Ok(());
        }
        let t = match transfer::resumable(ops, objects, authority, intent, runner)? {
            Some(found) => {
                let journaled = transfer::journaled(intent, &ops.journal(id)?, found.receipt())?;
                landed.insert(LandedT::of(&found, journaled))
            }
            None => {
                let done = transfer::work(deployments.slots(), ops, authority, intent, attempt)?;
                let t = landed.insert(LandedT {
                    phase_two_id: done.phase_two_id.clone(),
                    epoch: done.epoch,
                    receipt: done.receipt.clone(),
                    journaled: false,
                    ended: false,
                    pending: None,
                });
                transfer::record(ops, intent, &done)?;
                t.journaled = true;
                if transfer::finishable(ops, objects, intent)?.is_some() {
                    transfer::end(ops, objects, authority, intent, now)?;
                    t.ended = true;
                    return Ok(());
                }
                t
            }
        };
        match transfer::suffix(ops, objects, authority, intent, attempt, runner, now)? {
            Some(transfer::SuffixRun::Ended) => t.ended = true,
            Some(transfer::SuffixRun::Pending(reason)) => t.pending = Some(reason),
            None => {}
        }
        Ok(())
    };
    let result = steps();
    let outcome = match &landed {
        Some(_) => "transferred",
        None => outcome_of(transfer::stage(ops, intent), || {
            transfer::no_t_follows(ops, intent, attempt)
        }),
    };
    worked.tenant_id = Some(intent.tenant_id.clone());
    worked.outcome = Some(outcome);
    worked.landed = landed.clone();
    let mut event = json!({
        "event": "tenant_deployment_attempt",
        "actor": CLI_ACTOR,
        "operation_id": id,
        "attempt": attempt,
        "outcome": outcome,
    });
    if let Some(t) = &landed {
        event["epoch"] = json!(t.epoch);
        event["receipt_digest"] = json!(t.receipt);
        event["journal_recorded"] = json!(t.journaled);
        event["ended"] = json!(t.ended);
        if let Some(reason) = t.pending {
            event["suffix_pending"] = json!(reason);
        }
    }
    if let Err(error) = &result {
        event["code"] = json!(error.code);
    }
    let recorded = audit_event(log, event);
    match (result, landed) {
        (Ok(()), Some(t)) => Ok(json!({
            "outcome": outcome,
            "operation_id": id,
            "attempt": attempt,
            "audit_recorded": recorded,
            "transfer": {
                "phase_two_operation_id": t.phase_two_id,
                "epoch": t.epoch,
                "receipt_digest": t.receipt,
                "journal_recorded": t.journaled,
                "ended": t.ended,
                "suffix_pending": t.pending,
            },
            // A failed readback must not mask the recorded outcome.
            "operation": view(deployments, intent).ok(),
            "releases_recovered": recovered,
        })),
        (Ok(()), None) => Err(state_invalid()),
        (Err(mut error), landed) => {
            let unrecorded = if recorded {
                ""
            } else {
                "; the audit event was not recorded"
            };
            let after = match landed {
                Some(t) if !t.journaled => {
                    "; T landed but is not recorded in this operation's journal, so the transfer stays reserved"
                }
                Some(_) => "; T landed and is recorded, but the transfer did not end",
                None => "",
            };
            error.message = format!(
                "{}{after}; operation {id}, attempt {attempt}, outcome {outcome}{unrecorded}",
                error.message
            );
            Err(error)
        }
    }
}

/// Runs one command against open stores (blocking); the CLI's testable core.
/// Its lines go to stdout ([`run_to`]).
pub(super) fn run(
    deployments: &Deployments,
    store: &tenants::Store,
    log: Option<&audit::Log>,
    command: Command,
    now: u64,
) -> Result<Value, ApiError> {
    run_to(
        deployments,
        store,
        log,
        command,
        now,
        &mut std::io::stdout(),
    )
}

/// `deliver-writer-key`: the deployment's linked writer, created once with
/// its retained seed key through the isolation-bound production transport.
/// The transport refuses (`create_primitive_unproven`) unless the preflight
/// record under the locked admin directory declares an isolation boundary a
/// live RBAC read proves, with the writer inside it; nothing is then sent.
/// A profile with the generated seed installer also receives the published
/// seed as its operation-bound install bundle secret, only under the claim
/// that seeded the create and once that install is recorded as its fenced
/// journal step; the installer's run is not observed here and proves no
/// OD-002/OD-006 authority.
fn deliver_writer_key(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    actor: &str,
    deployment: &str,
    operation: Option<&str>,
    client_id: Option<String>,
    approved: Option<&ApprovedInstaller>,
) -> Result<Value, ApiError> {
    use super::seed::custody::delivery::{Delivery, deliver};
    let (loaded, profile, _) = linked_writer(deployments, deployment, operation)?;
    let (directory, _) = deployments
        .locked_admin
        .as_ref()
        .ok_or_else(|| invalid("writer key delivery needs the locked admin directory"))?;
    let intent = &loaded.intent;
    let writer = profile
        .resources()
        .iter()
        .find(|r| r.ownership == super::aca::Ownership::Owned && r.app)
        .map(|r| r.resource.clone())
        .ok_or_else(|| invalid("the linked create has no owned writer app"))?;
    let body = profile
        .bodies()
        .get(&writer)
        .ok_or_else(|| invalid("the linked create has no writer body"))?;
    // Delivery takes no claim of its own: it acts only under the claim that
    // seeded the create ([`seed_writer`]'s, still current), never one it
    // could win from another attempt. Nothing, not even a token, is
    // requested without it.
    let fence = seed_fence(&deployments.ops, &intent.operation_id)?;
    if approved.is_some_and(|approval| approval.fence != fence) {
        return Err(fence_stale());
    }
    // Isolation preflight itself reads ARM. Reconciliation of a recorded
    // delivery must still work after the candidate is gone.
    if super::aca::seed_install_operation(body).is_some()
        && !seed::custody::delivery::recorded(&deployments.ops, &intent.operation_id)?
    {
        seed::custody::delivery::pending_validator(deployments, intent)?;
    }
    let client = super::worker::delivery_arm(
        client_id.clone(),
        directory,
        &intent.operation_id,
        &writer,
        body,
    )?;
    let owner = format!("{}:{}", super::aca::OWNER_TAG, intent.tenant_id);
    let transport = client.key_delivery(&owner)?;
    let outcome = deliver(
        deployments,
        deployment,
        &fence,
        &transport,
        client_id,
        approved,
        |target| cloud_backup::azure::connect(target, None),
    )?;
    let outcome = match outcome {
        Delivery::Dispatched => "dispatched",
        Delivery::NamesPresent => "names_present",
    };
    if outcome == "dispatched" {
        audit_event(
            log,
            json!({
                "event": "tenant_writer_key_dispatched",
                "actor": actor,
                "deployment_id": deployment,
                "operation_id": intent.operation_id,
                "tenant_id": intent.tenant_id,
                "writer": writer,
            }),
        );
    }
    Ok(json!({
        "writer_key_delivery": {
            "deployment_id": deployment,
            "operation_id": intent.operation_id,
            "writer": writer,
            "outcome": outcome,
            "activation": "refused: the writer's received key and runtime provenance are not proven",
        }
    }))
}

/// The create `deployment` links, which must be `operation` when the
/// caller names one (a REST route's path), before anything changes.
fn linked_writer(
    deployments: &Deployments,
    deployment: &str,
    operation: Option<&str>,
) -> Result<(Loaded, super::aca::Profile, Value), ApiError> {
    let linked = super::archive_target::linked_writer(&deployments.ops, deployment)?;
    match operation {
        Some(operation) if operation != linked.0.intent.operation_id => Err(conflict(
            "deployment_operation_mismatch",
            "the deployment does not link this operation's create",
        )),
        _ => Ok(linked),
    }
}

/// The actuator attempt under which the locked admin seeds a create.
pub(super) const SEED_ATTEMPT: &str = "admin-seed";

pub(super) fn seed_fence(ops: &Operations, op: &str) -> Result<Fence, ApiError> {
    let journal = ops.journal(op)?;
    if journal.attempt.as_deref() != Some(SEED_ATTEMPT) || recorded_seed(&journal).is_none() {
        return Err(conflict(
            "seed_install_unauthorized",
            "the create is not held by the claim that seeded it; nothing is sent",
        ));
    }
    Ok(Fence {
        attempt: SEED_ATTEMPT.to_owned(),
        epoch: journal.fence,
    })
}

/// Only the linked installer opts into the existing custody protocol.
/// An exact submission retry can finish a seed interrupted after reservation.
fn seed_reserved_installer(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    actor: &str,
    intent: &Intent,
) -> Result<(), ApiError> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    else {
        return Ok(());
    };
    let Some(deployment) = target.deployment_id.as_deref() else {
        return Ok(());
    };
    let op = &intent.operation_id;
    let loaded = deployments.ops.load(op)?;
    if loaded.intent != *intent {
        return Err(state_invalid());
    }
    let profile = aca::Profile::resolve(&loaded)?;
    if profile.installer_body(op).is_none() {
        return Ok(());
    }
    let (snapshot, _) = deployments.objects.read()?;
    if !pending_create(&snapshot, intent) {
        return Ok(());
    }
    profile.require_bound_creates(op)?;
    if seed::custody::delivery::recorded(&deployments.ops, op)? {
        let (linked, profile, _) = linked_writer(deployments, deployment, Some(op))?;
        let fence = seed_fence(&deployments.ops, op)?;
        seed::custody::delivery::recorded_installer(deployments, &linked, &profile)?;
        deployments.ops.holds(op, &fence)?;
        return Ok(());
    }
    seed_writer(deployments, log, actor, deployment, Some(op))?;
    if dedicated::binding(&intent.payload).is_some() {
        // Establish the same locked validator and public bundle as a paired
        // advanced Create, without sending the bundle to the dashboard.
        installer_reader_trust(deployments, intent)?;
    }
    Ok(())
}

/// Reject incompatible profiles before `accept` retains anything. Ordinary
/// creates do not require an installer or a linked control projection.
fn check_reader_trust(
    deployments: &Deployments,
    actor: &str,
    input: &Submission,
) -> Result<(), ApiError> {
    let unavailable = || {
        conflict(
            "reader_trust_unavailable",
            "paired reader trust requires a linked, automatically seeded installer with a control projection",
        )
    };
    let Payload::Create {
        writer_profile,
        archive_target: Some(target),
        ..
    } = &input.request
    else {
        return Err(unavailable());
    };
    if !deployments.auto_seed_installer
        || target.deployment_id.is_none()
        || target.control_projection.is_none()
    {
        return Err(unavailable());
    }
    let op = Operations::operation_id(actor, &input.idempotency_key);
    let bytes = input
        .contents
        .iter()
        .find(|text| sha256_hex(text.as_bytes()) == *writer_profile)
        .ok_or_else(|| invalid("the writer profile is missing"))?;
    let profile = aca::Profile::parse(bytes.as_bytes())?;
    let body = profile.installer_body(&op).ok_or_else(unavailable)?;
    if !target
        .writer_identities
        .iter()
        .any(|id| seed::custody::runtime::matches_identity(body, id))
    {
        return Err(unavailable());
    }
    profile.require_bound_creates(&op)?;
    // ITEM-010: also refuses opting a stored create in from another layout.
    super::archive_target::check_namespace(target, true)
}

/// A reader requested before delivery needs the same tenant validator as
/// the writer. Never infer an installed bundle from current operator files.
fn installer_reader_trust(deployments: &Deployments, intent: &Intent) -> Result<Value, ApiError> {
    let op = &intent.operation_id;
    let lock = deployments.seed_lock(op)?;
    let _guard = lock.lock().map_err(crate::server::internal)?;
    let ops = &deployments.ops;
    let fence = seed_fence(ops, op)?;
    let check = || {
        if !pending_create(&deployments.objects.read()?.0, intent)
            || seed::custody::delivery::recorded(ops, op)?
        {
            return Err(conflict(
                "reader_trust_unavailable",
                "reader trust requires an undelivered, reserved installer",
            ));
        }
        ops.holds(op, &fence)
    };
    check()?;
    let bundle = seed::custody::delivery::reader_trust(deployments, intent)?;
    check()?;
    Ok(bundle)
}

pub(super) fn pending_create(snapshot: &Snapshot, intent: &Intent) -> bool {
    reserved_create(snapshot, intent) && snapshot.writer_profile(&intent.tenant_id).is_none()
}

pub(super) fn reserved_create(snapshot: &Snapshot, intent: &Intent) -> bool {
    matches!(holds(snapshot, intent), Some(Slot::Reserved {
        kind: Kind::Create, request_digest, cancellation_requested: false,
        receipt: None, expected_route: None, ..
    }) if request_digest == &intent.request_digest)
        && snapshot.record_for(&intent.tenant_id).is_none()
}

/// `seed-writer`: the deployment's linked encrypted create seeded under the
/// locked admin directory with its retained original, then published to
/// the writer and storage its accepted profile configures. It claims the
/// operation as [`SEED_ATTEMPT`] (refused while any other attempt holds
/// it) and keeps every admission, replay and unknown-outcome rule of
/// [`super::seed::seed_writer`]. It sends nothing to ARM and installs
/// nothing: the generated installer receives the seed only through
/// [`deliver_writer_key`], and OD-002 and activation stay refused.
fn seed_writer(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    actor: &str,
    deployment: &str,
    operation: Option<&str>,
) -> Result<Value, ApiError> {
    let (loaded, profile, _) = linked_writer(deployments, deployment, operation)?;
    if profile.seed_key_version().is_none() {
        return Err(invalid(
            "seed-writer seeds only an encrypted create whose key the admin directory holds",
        ));
    }
    let intent = &loaded.intent;
    let lock = deployments.seed_lock(&intent.operation_id)?;
    let _guard = lock.lock().map_err(crate::server::internal)?;
    let custody = deployments.custody()?;
    let original = custody.original(&deployments.ops, &loaded, &profile, None)?;
    let handoff = deployments.handoff()?;
    // Refuse an unconfigured destination before the claim changes anything.
    super::seed::configured_destination(&profile)?;
    seed::storage::verify(&deployments.ops, &profile, intent)?;
    // Cancellation may have won while this submission waited for the seed lock.
    if deployments.ops.terminal(&intent.operation_id)?.is_some()
        || !pending_create(&deployments.objects.read()?.0, intent)
    {
        return Err(conflict(
            "operation_not_provisionable",
            "the create no longer holds an uncancelled reservation",
        ));
    }
    let fence = deployments
        .ops
        .claim(&intent.operation_id, SEED_ATTEMPT, None)?;
    let manifest = super::seed::seed_writer(
        &deployments.ops,
        &deployments.objects,
        handoff,
        &intent.operation_id,
        &fence,
        &custody.seeds()?,
        &original,
    )?;
    audit_event(
        log,
        json!({
            "event": "tenant_writer_seed_published",
            "actor": actor,
            "deployment_id": deployment,
            "operation_id": intent.operation_id,
            "tenant_id": intent.tenant_id,
            "seed_lineage": manifest.receipt.lineage,
            "seed_digest": manifest.receipt.database_digest,
            "destination_digest": manifest.destination_digest,
        }),
    );
    Ok(json!({
        "writer_seed": {
            "deployment_id": deployment,
            "operation_id": intent.operation_id,
            "seed_lineage": manifest.receipt.lineage,
            "seed_digest": manifest.receipt.database_digest,
            "destination_digest": manifest.destination_digest,
            "install": "refused: installing the published seed into the writer's mount is not qualified (OD-002)",
            "activation": "refused: the writer's received key and runtime provenance are not proven",
        }
    }))
}

/// [`run`], writing the command's stdout lines to `out`: campaign-binding's,
/// transfer-stage's, and decision 41 amendment A's (`transfer-report`'s, and
/// `work`'s drv forms'), each on every outcome of its verb.
pub(super) fn run_to(
    deployments: &Deployments,
    store: &tenants::Store,
    log: Option<&audit::Log>,
    command: Command,
    now: u64,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
        serde_json::from_slice(bytes)
            .map_err(|_| invalid("the request file is not a valid request"))
    }
    match command {
        Command::Submit {
            kind,
            tenant,
            request,
        } => {
            let accepted = accept(
                deployments,
                CLI_ACTOR,
                kind,
                tenant.as_deref(),
                parse(&request)?,
                now,
            )?;
            let intent = &accepted.intent;
            if deployments.ops.terminal(&intent.operation_id)?.is_none() {
                let tenant = match kind {
                    Kind::Create => Some(local_tenant(store, log, intent)?),
                    _ => None,
                };
                reserve_for(deployments, intent, tenant.as_ref(), now)?;
            }
            if !accepted.duplicate {
                audit_event(log, accepted_event(CLI_ACTOR, &accepted));
            }
            Ok(json!({"duplicate": accepted.duplicate, "operation": view(deployments, intent)?}))
        }
        Command::Status { operation } => cli_status(deployments, &operation),
        Command::Ready {
            operation,
            writer_app,
            validator,
            files,
            client_id,
            control,
        } => super::ready::ready(
            &deployments.ops,
            &control.ok_or_else(|| invalid("ready needs its control target"))?,
            &operation,
            &writer_app,
            &validator,
            &files,
            client_id,
            deployments.handoff.as_ref(),
            deployments.custody().ok().as_ref(),
        ),
        Command::TransferReport { tenant, authority } => {
            transfer::report_to(&deployments.objects, &authority, &tenant, out)
        }
        Command::CampaignBinding {
            tenant,
            control_target,
            authority_target,
            authority_key,
        } => super::campaign_binding::campaign_binding(
            &deployments.ops,
            &control_target,
            &authority_target,
            authority_key.as_deref(),
            &tenant,
            out,
        ),
        Command::TransferStage {
            operation,
            attempt,
            authority,
        } => {
            let operation = match operation {
                OperationSource::Flag(operation) => operation,
                OperationSource::Drv(drv) => requested_operation(&deployments.ops, &drv, "stage")?,
            };
            super::campaign_binding::transfer_stage_verb(
                &deployments.ops,
                &deployments.objects,
                &authority,
                &operation,
                &attempt,
                out,
            )
        }
        Command::Transfer {
            tenant,
            request,
            authority,
        } => {
            // W6: the TransferRequest an `xfer` request references, read
            // through the evidence pair before anything is written.
            let (request, drv) = match request {
                RequestSource::File(bytes) => (bytes, None),
                RequestSource::Drv(drv) => {
                    let read = drv_request::read::<drv_request::XferValues>(
                        drv.evidence.as_ref(),
                        &drv.prefix,
                        &drv.expected("xfer"),
                    )?;
                    let bytes = drv_request::read_artifact(
                        drv.evidence.as_ref(),
                        &drv.prefix,
                        "request",
                        &read.values.request,
                        MAX_BYTES,
                    )?;
                    (bytes, Some(read))
                }
            };
            let submission: Submission = parse(&request)?;
            let payload = &submission.request;
            if payload.kind() != Kind::Transfer || payload.tenant_id() != Some(tenant.as_str()) {
                return Err(invalid(
                    "the request kind or tenant does not match the route",
                ));
            }
            payload.validate()?;
            let Payload::Transfer { target, .. } = payload else {
                return Err(state_invalid());
            };
            // DD-009 decision 23 addendum: the marker and the exact target,
            // from one read of the authority, before anything is written.
            let marked = transfer::check(&authority, &tenant, target)?;
            // W6: the `xfer` request's single-use marker, the first write.
            if let Some(read) = &drv {
                consume_request(&deployments.ops, read)?;
            }
            let accepted = accept(
                deployments,
                CLI_ACTOR,
                Kind::Transfer,
                Some(&tenant),
                submission,
                now,
            )?;
            if !accepted.duplicate {
                audit_event(log, accepted_event(CLI_ACTOR, &accepted));
            }
            let intent = &accepted.intent;
            transfer::reserve(&deployments.ops, &deployments.objects, intent, &marked, now)
                .and_then(|()| {
                    transfer::bind(&deployments.ops, &deployments.objects, &authority, intent)
                })
                .map_err(|mut error| {
                    error.message = format!(
                        "{}; transfer operation {} was accepted: read its status",
                        error.message, intent.operation_id
                    );
                    error
                })?;
            Ok(json!({"duplicate": accepted.duplicate, "operation": view(deployments, intent)?}))
        }
        Command::ArchiveTarget { deployment } => Ok(json!({
            "archive_target": super::archive_target::writer_secret_with_custody(
                &deployments.ops, &deployment, || deployments.custody()
            )?
        })),
        Command::DeliverWriterKey {
            deployment,
            client_id,
        } => deliver_writer_key(
            deployments,
            log,
            CLI_ACTOR,
            &deployment,
            None,
            client_id,
            None,
        ),
        Command::SeedWriter { deployment } => {
            seed_writer(deployments, log, CLI_ACTOR, &deployment, None)
        }
        Command::BootstrapWriter {
            operation,
            request,
            controller,
        } => {
            let client = controller
                .ok_or_else(|| invalid("bootstrap-writer requires a managed control identity"))?;
            bootstrap_writer::managed(deployments, log, &operation, &request, &client)
        }
        Command::ApproveReaders { request } => {
            let (view, new) =
                super::archive_target::approve_readers(&deployments.ops, &parse(&request)?)?;
            if new {
                audit_event(log, reader_approval_event(CLI_ACTOR, &view));
            }
            Ok(json!({"reader_approval": view}))
        }
        Command::Act {
            operation,
            verb,
            request,
        } => {
            let (result, _) = act(
                deployments,
                CLI_ACTOR,
                &operation,
                &verb,
                parse(&request)?,
                false,
                None,
                now,
            )?;
            audit_event(log, action_event(CLI_ACTOR, &operation, &verb));
            Ok(result)
        }
        Command::TransferCancel {
            operation,
            request,
            authority,
        } => {
            let (result, _) = act(
                deployments,
                CLI_ACTOR,
                &operation,
                "cancel",
                parse(&request)?,
                false,
                Some(&authority),
                now,
            )?;
            audit_event(log, action_event(CLI_ACTOR, &operation, "cancel"));
            Ok(result)
        }
        Command::Work {
            operation,
            attempt,
            client_id,
            preflight,
        } => work(
            deployments,
            log,
            // The proofs resolve per profile from the operator's record and
            // live usages; with no admin directory, preflight refuses before
            // the adapter is built or anything is claimed.
            &match &preflight {
                Some(admin) => super::worker::Proofs::production(&admin.0, client_id.clone(), now),
                None => super::worker::Proofs::default(),
            },
            &super::worker::production_arm(
                client_id,
                preflight.as_ref().map(|admin| admin.0.clone()),
                deployments.work_reader_source(operation.as_deref(), preflight.as_ref()),
            ),
            operation.as_deref(),
            &attempt,
            now,
        ),
        // A transfer's work needs no proof and builds no ARM adapter
        // ([`transfer_work`], with production's runners).
        Command::TransferWork {
            work,
            attempt,
            authority,
        } => transfer_work(
            deployments,
            log,
            work,
            &authority,
            &attempt,
            now,
            &QualifiedRunners,
            out,
        ),
    }
}

/// What `work` runs a transfer's staged suffix with: the suffix flags' run
/// of an operation, or a requested run (W6), each with the deployments its
/// invocation connected. Production's are [`QualifiedRunners`].
trait StagedRunners {
    type Runner: transfer::SuffixRunner;

    /// The staged run `staged`'s flags name, of the transfer `operation`.
    fn flagged(
        &self,
        staged: &super::suffix_context::StagedSuffix,
        operation: &str,
    ) -> Result<(Deployments, Self::Runner), ApiError>;

    /// The staged run `requested` names, with its request's operation.
    fn requested(
        &self,
        requested: &super::suffix_context::RequestedSuffix,
    ) -> Result<(String, Deployments, Self::Runner), ApiError>;
}

/// Production's staged runs: each runner exists only once its run
/// qualified (`suffix_context`).
struct QualifiedRunners;

impl StagedRunners for QualifiedRunners {
    type Runner = super::suffix_context::QualifiedSuffixRunner;

    fn flagged(
        &self,
        staged: &super::suffix_context::StagedSuffix,
        operation: &str,
    ) -> Result<(Deployments, Self::Runner), ApiError> {
        staged.runner(operation)
    }

    fn requested(
        &self,
        requested: &super::suffix_context::RequestedSuffix,
    ) -> Result<(String, Deployments, Self::Runner), ApiError> {
        requested.runner()
    }
}

/// `work` on a transfer. A staged run's runner, its flags' or its
/// request's (W6), is decided first, from `runners`; W6's `work` request
/// (T, unstaged) is consumed. Either is before `work` sweeps, claims or
/// writes anything (DD-009 E7 ruling 5(c)). A staged run works with that
/// runner, on the control state and operation records its invocation
/// connected from one read of the control target, never on `deployments`
/// (the slices 3-4 review's finding 4). Any other work runs
/// [`transfer::Unqualified`] on `deployments`.
///
/// Decision 41 amendment A: a drv form's work (its request's or its staged
/// run's) then writes [`DRV_WORK_MARKER`]'s line to `out`, on every outcome
/// ([`WorkLine`]), in campaign-binding's grammar. A line that cannot be
/// written fails a success `internal_error`, so exit 0 means it was
/// written; a refusal keeps its own error. Work that names its operation
/// writes nothing.
#[allow(clippy::too_many_arguments)]
fn transfer_work<R: StagedRunners>(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    work: TransferWorkSource,
    authority: &transfer::Authority,
    attempt: &str,
    now: u64,
    runners: &R,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    let drv = !matches!(work, TransferWorkSource::Operation { .. });
    let mut worked = Worked::default();
    let result = transfer_worked(
        deployments,
        log,
        work,
        authority,
        attempt,
        now,
        runners,
        &mut worked,
    );
    if !drv {
        return result;
    }
    let code = result.as_ref().err().map(|error| error.code);
    let written = super::campaign_binding::write_line(
        out,
        DRV_WORK_MARKER,
        &WorkLine::of(&worked, attempt, code),
    );
    match (result, written) {
        (Ok(_), Err(error)) => Err(error),
        (result, _) => result,
    }
}

/// [`transfer_work`]'s work, recording what it did in `worked`.
#[allow(clippy::too_many_arguments)]
fn transfer_worked<R: StagedRunners>(
    deployments: &Deployments,
    log: Option<&audit::Log>,
    work: TransferWorkSource,
    authority: &transfer::Authority,
    attempt: &str,
    now: u64,
    runners: &R,
    worked: &mut Worked,
) -> Result<Value, ApiError> {
    let (operation, staged) = match work {
        TransferWorkSource::Operation { operation, suffix } => {
            let staged = suffix
                .map(|staged| runners.flagged(&staged, &operation))
                .transpose()?;
            (operation, staged)
        }
        TransferWorkSource::Drv(drv) => {
            (requested_operation(&deployments.ops, &drv, "work")?, None)
        }
        TransferWorkSource::Suffix(requested) => {
            let (operation, staged_deployments, runner) = runners.requested(&requested)?;
            (operation, Some((staged_deployments, runner)))
        }
    };
    worked.operation_id = Some(operation.clone());
    let (deployments, runner): (&Deployments, &dyn transfer::SuffixRunner) = match &staged {
        Some((staged_deployments, runner)) => (staged_deployments, runner),
        None => (deployments, &transfer::Unqualified),
    };
    work_with(
        deployments,
        log,
        &super::worker::Proofs::default(),
        &super::worker::production_arm(None, None, None),
        Some(&operation),
        Some(authority),
        attempt,
        runner,
        now,
        worked,
    )
}

/// `--admin-dir`'s control-state lock, held until the returned guard drops;
/// the OS releases it if the process dies. One command at a time runs per
/// admin directory, shared with `control-state`: another is 409
/// `admin_dir_busy`. A path that is not a directory is `invalid_arguments`,
/// and a lock file that cannot be opened is `admin_dir_invalid`.
pub(super) fn hold_admin_dir(
    admin_dir: &std::path::Path,
    usage: &str,
) -> Result<(PathBuf, ControlStateLock), ApiError> {
    use crate::server::gateway_mode::CONTROL_STATE_LOCK;
    let directory = std::fs::canonicalize(admin_dir)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_arguments",
                format!("--admin-dir must be an existing admin directory; usage: {usage}"),
            )
        })?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(CONTROL_STATE_LOCK))
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "admin_dir_invalid",
                format!("control-state lock: {}", error.kind()),
            )
        })?;
    let lock = ControlStateLock::acquire(lock).map_err(|_| {
        ApiError::new(
            StatusCode::CONFLICT,
            "admin_dir_busy",
            "another control-state command is running on this admin directory",
        )
    })?;
    Ok((directory, lock))
}

/// `vlite-server tenant-deployment`: the managed tenant-deployment surface
/// from the command line (ITEM-005), with the REST routes' contracts. One
/// command at a time runs per admin directory (`control-state.lock`, shared
/// with `control-state`, else `admin_dir_busy`). Blocking: call off the
/// async runtime.
pub fn tenant_deployment_command(args: &[OsString]) -> Result<Value, String> {
    tenant_deployment_command_to(args, &mut std::io::stdout())
}

/// The command lines whose verb writes a marker line first on every outcome
/// (decision 41 amendment A), from their args before they are parsed.
#[derive(Clone, Copy)]
enum Lined {
    /// `transfer-report` ([`transfer::REPORT_MARKER`]).
    Report,
    /// `work` with `--request` or `--suffix-request` ([`DRV_WORK_MARKER`]).
    DrvWork,
}

impl Lined {
    /// Which `args` name. `work`'s flags are read where the flag parser
    /// reads them: every other argument, each followed by its value.
    fn of(args: &[OsString]) -> Option<Self> {
        let (verb, rest) = args.split_first()?;
        if verb == "transfer-report" {
            return Some(Self::Report);
        }
        (verb == "work"
            && rest
                .iter()
                .step_by(2)
                .any(|flag| flag == "--request" || flag == "--suffix-request"))
        .then_some(Self::DrvWork)
    }

    /// Writes the line of a refusal before the verb ran: `error`'s code
    /// (its text before the first `: `), every other member null. Best
    /// effort: the refusal stands whether or not it is written.
    fn refused(self, out: &mut dyn std::io::Write, error: &str) {
        let code = match error.split_once(": ") {
            Some((code, _))
                if !code.is_empty()
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
            {
                code
            }
            _ => "internal_error",
        };
        let _ = match self {
            Self::Report => transfer::write_refused(out, code),
            Self::DrvWork => super::campaign_binding::write_line(
                out,
                DRV_WORK_MARKER,
                &WorkLine::of(&Worked::default(), "", Some(code)),
            ),
        };
    }
}

/// [`tenant_deployment_command`], writing its stdout lines to `out`. A
/// lined command's verb writes its own line ([`run_to`]); a refusal before
/// it runs writes one with only its code ([`Lined::refused`]).
pub(super) fn tenant_deployment_command_to(
    args: &[OsString],
    out: &mut dyn std::io::Write,
) -> Result<Value, String> {
    // DD-009 decision 41 P5: d9-accept parses its own flags, so that every
    // refusal, an argument's included, prints its refusal line first.
    if let Some((verb, rest)) = args.split_first()
        && verb == "d9-accept"
    {
        return super::d9_accept::cli(rest, USAGE, out, |files| {
            super::trusted_invocation::DrvConnected::connect(files)
        });
    }
    if let Some((verb, rest)) = args.split_first()
        && verb == "app-names"
    {
        return app_names(rest);
    }
    if let Some((verb, rest)) = args.split_first()
        && verb == "seed-install"
    {
        return seed_install(rest);
    }
    let mut ran = false;
    let result = command_to(args, out, &mut ran);
    if let (Err(error), Some(lined), false) = (&result, Lined::of(args), ran) {
        lined.refused(out, error);
    }
    result
}

/// `app-names`: the operation ID a create submitted by `--principal`
/// (default the command line's own actor) under `--key` receives, with the
/// operation-bound names ([`aca::bound_app_name`]) its profile must give
/// each labelled owned app and its seed key reference. Offline and pure:
/// it reads no admin directory or store, and names nothing as reserved.
fn app_names(args: &[OsString]) -> Result<Value, String> {
    use crate::server::gateway_mode::{flags, utf8};
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
    let mut values = flags(args, &["--key", "--labels", "--principal"], USAGE)?;
    let mut take = |name: &'static str| {
        values
            .remove(name)
            .map(|value| utf8(name, value))
            .transpose()
    };
    let key = take("--key")?.ok_or_else(|| usage("--key is required"))?;
    let labels = take("--labels")?.ok_or_else(|| usage("--labels is required"))?;
    let principal = take("--principal")?.unwrap_or_else(|| CLI_ACTOR.to_owned());
    if !text(&principal) || !text(&key) || key.len() > 256 {
        return Err(usage(
            "--principal and --key must be 1-256 printable characters",
        ));
    }
    let id = Operations::operation_id(&principal, &key);
    let mut apps = serde_json::Map::new();
    for label in labels.split(',') {
        let name = aca::bound_app_name(&id, label).ok_or_else(|| {
            usage("each label must be 1-15 lowercase letters, digits or single hyphens, starting with a letter")
        })?;
        if apps.insert(label.to_owned(), json!(name)).is_some() {
            return Err(usage("a label is given more than once"));
        }
    }
    let seed = aca::seed_key_reference(&id).map_err(|error| usage(&error.message))?;
    Ok(json!({
        "principal": principal,
        "operation_id": id,
        "apps": apps,
        "seed_key_reference": seed,
    }))
}

/// `seed-install --operation <id>`: the fixed verb of the generated seed
/// installer init container ([`aca::seed_install_init`]). It reads the
/// delivered bundle and key from its own fixed mount and environment and
/// places the verified seed create-only at the writer's database path
/// ([`seed::install::install`]). It reads no admin directory and claims no
/// authority: running it is not OD-002 or OD-006 approval.
fn seed_install(args: &[OsString]) -> Result<Value, String> {
    use crate::server::gateway_mode::{flags, utf8};
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
    let mut values = flags(args, &["--operation"], USAGE)?;
    let operation = values
        .remove("--operation")
        .map(|value| utf8("--operation", value))
        .transpose()?
        .ok_or_else(|| usage("--operation is required"))?;
    if !is_hex(&operation, 32) {
        return Err(usage("--operation must be 32 lowercase hex characters"));
    }
    let key = std::env::var("VLITE_ENCRYPTION_KEY_HEX").unwrap_or_default();
    let result = seed::install::install(
        std::path::Path::new(seed::install::BUNDLE_PATH),
        std::path::Path::new(seed::install::DATA_DIR),
        std::path::Path::new(seed::install::DATABASE_PATH),
        &operation,
        &key,
    );
    crate::crypto::wipe(&mut key.into_bytes());
    let installed = result.map_err(|error| format!("{}: {}", error.code, error.message))?;
    Ok(json!({
        "placement": match installed.outcome {
            seed::install::Outcome::Placed(seed::Placement::Created) => "created",
            seed::install::Outcome::Placed(seed::Placement::Matched) => "matched",
            seed::install::Outcome::Restarted => "restarted",
        },
        "operation_id": installed.receipt.operation_id,
        "lineage": installed.receipt.lineage,
        "database_digest": installed.receipt.database_digest,
        "completion_digest": installed.completion_digest,
    }))
}

/// [`tenant_deployment_command_to`] past d9-accept: `ran` is set once the
/// verb runs.
fn command_to(
    args: &[OsString],
    out: &mut dyn std::io::Write,
    ran: &mut bool,
) -> Result<Value, String> {
    let (mut command, source, admin_dir) = parse_command(args)?;
    let (directory, lock) = hold_admin_dir(&admin_dir, USAGE)
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    if let Command::Ready { control, .. } = &mut command {
        *control = Some(source.clone());
    }
    let io = |what: &'static str| {
        move |error: std::io::Error| format!("admin_dir_invalid: {what}: {}", error.kind())
    };
    let log = audit::Log::open(&directory).map_err(io("audit log"))?;
    let store = tenants::Store::load(&directory).map_err(io("tenants"))?;
    let deployments = if let Command::BootstrapWriter { controller, .. } = &mut command {
        let (deployments, client) = bootstrap_writer::connect(&source)?;
        *controller = Some(client);
        deployments
    } else if let Command::Work { client_id, .. } = &mut command {
        let (sets, client) = cloud_recovery::connect_with_client(
            &source.target_file,
            source.shared_key_file.as_deref(),
        )
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
        *client_id = client;
        let (store, prefix) = sets.coordination();
        let (object, operations) = Deployments::names(&prefix, &source.object);
        Deployments::new(store, &object, &operations)
    } else {
        Deployments::connect(&source)
            .map_err(|error| format!("{}: {}", error.code, error.message))?
    };
    let deployments = if matches!(
        command,
        Command::Submit {
            kind: Kind::Create,
            ..
        } | Command::ArchiveTarget { .. }
            | Command::DeliverWriterKey { .. }
            | Command::SeedWriter { .. }
            | Command::BootstrapWriter { .. }
    ) {
        Deployments {
            locked_admin: Some((directory, lock)),
            ..deployments
        }
    } else if let Command::Work { preflight, .. } = &mut command {
        *preflight = Some(Arc::new((directory, lock)));
        deployments
    } else {
        // The lock still spans the command.
        deployments
    };
    *ran = true;
    run_to(&deployments, &store, Some(&log), command, now(), out)
        .map_err(|error| format!("{}: {}", error.code, error.message))
}

/// The command `args` name (every verb but d9-accept), with its control
/// target and its admin directory, before that directory is locked or any
/// store is touched. The control-state object is a name only, so it is
/// checked before the verb reads anything it names: a request file, or a
/// target file it connects without sending a request (the W6 review's
/// finding 1).
pub(super) fn parse_command(
    args: &[OsString],
) -> Result<(Command, control_state::Source, PathBuf), String> {
    use crate::server::gateway_mode::{flags, utf8};
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
    let (verb, rest) = args
        .split_first()
        .ok_or_else(|| usage("a verb is required"))?;
    let verb = verb
        .to_str()
        .ok_or_else(|| usage("the verb is not recognized"))?
        .to_owned();
    let kind = match verb.as_str() {
        "create" => Some(Kind::Create),
        "readers" => Some(Kind::SetReaders),
        "migrate" => Some(Kind::Migrate),
        "retire" => Some(Kind::Retire),
        "status" | "ready" | "archive-target" | "deliver-writer-key" | "seed-writer"
        | "approve-readers" | "work" | "transfer-report" | "transfer" | "campaign-binding"
        | "transfer-stage" | "bootstrap-writer" => None,
        other if Verb::parse(other).is_some() => None,
        _ => return Err(usage("the verb is not recognized")),
    };
    // DD-009 decision 23(a): the target's coordination store, for the
    // transfer verbs and a transfer's work and cancel.
    const AUTHORITY: [&str; 2] = ["--authority-target-file", "--authority-shared-key-file"];
    // DD-009 decision 41 W6: the evidence pair a drv step reads its request
    // through (a staged run's files include them too).
    const EVIDENCE: [&str; 2] = ["--evidence-target-file", "--evidence-shared-key-file"];
    let mut allowed = vec![
        "--target-file",
        "--object",
        "--shared-key-file",
        "--admin-dir",
    ];
    match kind {
        Some(Kind::Create) => allowed.push("--request-file"),
        Some(_) => allowed.extend(["--request-file", "--tenant"]),
        None if verb == "status" => allowed.push("--operation"),
        None if verb == "ready" => allowed.extend(
            [
                "--operation",
                "--writer-app",
                "--gateway-trust-file",
                "--validator",
                "--validator-signer-file",
            ]
            .iter()
            .chain(&AUTHORITY),
        ),
        None if verb == "archive-target" => allowed.push("--deployment"),
        None if verb == "deliver-writer-key" => allowed.push("--deployment"),
        None if verb == "seed-writer" => allowed.push("--deployment"),
        None if verb == "bootstrap-writer" => {
            allowed.retain(|flag| *flag != "--shared-key-file");
            allowed.extend(["--operation", "--request-file"]);
        }
        None if verb == "approve-readers" => allowed.push("--request-file"),
        None if verb == "work" => allowed.extend(
            [
                "--operation",
                "--aca-job",
                "--request",
                "--suffix-request",
                "--tenant",
            ]
            .iter()
            .chain(&AUTHORITY)
            .chain(&SUFFIX),
        ),
        None if verb == "transfer-report" => allowed.extend(["--tenant"].iter().chain(&AUTHORITY)),
        None if verb == "campaign-binding" => allowed.extend(["--tenant"].iter().chain(&AUTHORITY)),
        None if verb == "transfer-stage" => allowed.extend(
            ["--operation", "--request", "--tenant"]
                .iter()
                .chain(&AUTHORITY)
                .chain(&EVIDENCE),
        ),
        None if verb == "transfer" => allowed.extend(
            ["--tenant", "--request-file", "--request"]
                .iter()
                .chain(&AUTHORITY)
                .chain(&EVIDENCE),
        ),
        None if verb == "cancel" => {
            allowed.extend(["--operation", "--request-file"].iter().chain(&AUTHORITY))
        }
        None => allowed.extend(["--operation", "--request-file"]),
    }
    let mut values = flags(rest, &allowed, USAGE)?;
    // W6: in a drv job, `--request <n>` names the step's request, or
    // `--suffix-request <n>` the staged run's (the section 1.8 addendum,
    // section A). Either replaces `--request-file` or `--operation`, admits
    // no staged run's flag, and needs `--tenant` (the job's tenant, 32
    // lowercase hex) and the evidence target. Without one, `work` and
    // `transfer-stage` take no `--tenant`, and only `work` takes the
    // evidence target, as a staged run's.
    let flag = match (
        values.remove("--request"),
        values.remove("--suffix-request"),
    ) {
        (Some(_), Some(_)) => return Err(usage("--request excludes --suffix-request")),
        (Some(value), None) => Some(("--request", value)),
        (None, Some(value)) => Some(("--suffix-request", value)),
        (None, None) => None,
    };
    let drv_args = match flag {
        Some((flag, value)) => {
            let n = request_n(&value)
                .ok_or_else(|| usage(&format!("{flag} must be one ASCII digit")))?;
            if let Some(excluded) = [
                "--request-file",
                "--operation",
                "--suffix-attempt",
                "--suffix-fence",
                "--campaign-binding-file",
                "--c4-foundation-file",
                "--c4-live-file",
                "--successor-route-file",
            ]
            .into_iter()
            .find(|name| values.contains_key(name))
            {
                return Err(usage(&format!("{flag} excludes {excluded}")));
            }
            let tenant = utf8(
                "--tenant",
                values
                    .remove("--tenant")
                    .ok_or_else(|| usage(&format!("{flag} needs --tenant")))?,
            )?;
            if !is_hex(&tenant, 32) {
                return Err(usage("--tenant must be 32 lowercase hex"));
            }
            let target = values
                .remove(EVIDENCE[0])
                .ok_or_else(|| usage(&format!("{flag} needs --evidence-target-file")))?;
            let key = values.remove(EVIDENCE[1]).map(PathBuf::from);
            Some(DrvArgs {
                flag,
                n,
                tenant,
                evidence: (PathBuf::from(target), key),
            })
        }
        None => {
            if verb != "work"
                && let Some(name) = EVIDENCE.into_iter().find(|name| values.contains_key(name))
            {
                return Err(usage(&format!("{name} applies only with --request")));
            }
            if matches!(verb.as_str(), "work" | "transfer-stage") && values.contains_key("--tenant")
            {
                let flags = if verb == "work" {
                    "--request or --suffix-request"
                } else {
                    "--request"
                };
                return Err(usage(&format!(
                    "--tenant applies to {verb} only with {flags}"
                )));
            }
            None
        }
    };
    let authority_files = match (
        values.remove(AUTHORITY[0]).map(PathBuf::from),
        values.remove(AUTHORITY[1]).map(PathBuf::from),
    ) {
        (Some(target), key) => Some((target, key)),
        (None, None) => None,
        (None, Some(_)) => {
            return Err(usage(
                "--authority-shared-key-file needs --authority-target-file",
            ));
        }
    };
    if verb == "work"
        && authority_files.is_some()
        && drv_args.is_none()
        && !values.contains_key("--operation")
    {
        return Err(usage(
            "--authority-target-file applies only to the work of one transfer (--operation)",
        ));
    }
    if let Some(args) = &drv_args
        && authority_files.is_none()
    {
        return Err(usage(&format!(
            "{} needs --authority-target-file",
            args.flag
        )));
    }
    let suffix = suffix_flags(&mut values, &usage)?;
    if suffix.is_some() && authority_files.is_none() {
        return Err(usage(
            "the suffix flags apply only to the work of one transfer (--operation and --authority-target-file)",
        ));
    }
    // A staged run connects its control target from its own one read, with
    // this key file alone (`trusted_invocation::Control`).
    let control_key = values.get("--shared-key-file").map(PathBuf::from);
    // Connects to the target's coordination store (no request is sent).
    let connect = |(target, key): (PathBuf, Option<PathBuf>)| {
        transfer::Authority::connect(&target, key.as_deref())
    };
    // OD-002: the worker's own ACA Job, rendered from the validated
    // deployment config; checked before any file, lock or store is touched.
    let aca_job = values
        .remove("--aca-job")
        .map(|value| utf8("--aca-job", value))
        .transpose()?;
    let aca_job = match aca_job.as_deref() {
        None => None,
        Some(id) => Some(super::worker::aca_job_name(id).ok_or_else(|| {
            "invalid_arguments: --aca-job must be an ACA Job resource ID \
             /subscriptions/<sub>/resourceGroups/<group>/providers/Microsoft.App/jobs/<job>"
                .to_owned()
        })?),
    };
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(&format!("{name} is required")))
    };
    let source = control_state::Source {
        target_file: PathBuf::from(required("--target-file")?),
        object: utf8("--object", required("--object")?)?,
        shared_key_file: None,
    };
    let admin_dir = PathBuf::from(required("--admin-dir")?);
    // Before the verb reads or connects anything (the W6 review's finding 1).
    source
        .validate()
        .map_err(|error| format!("invalid_arguments: {error}"))?;
    let command = match kind {
        Some(kind) => Command::Submit {
            kind,
            tenant: match kind {
                Kind::Create => None,
                _ => Some(utf8("--tenant", required("--tenant")?)?),
            },
            request: read_request(&PathBuf::from(required("--request-file")?))?,
        },
        None if verb == "status" => Command::Status {
            operation: utf8("--operation", required("--operation")?)?,
        },
        None if verb == "ready" => {
            let operation = utf8("--operation", required("--operation")?)?;
            let writer_app = utf8("--writer-app", required("--writer-app")?)?;
            let validator = utf8("--validator", required("--validator")?)?;
            super::ready::request_valid(&operation, &writer_app, &validator).map_err(usage)?;
            let trust = PathBuf::from(required("--gateway-trust-file")?);
            let (authority_target, authority_key) =
                authority_files.ok_or_else(|| usage("--authority-target-file is required"))?;
            Command::Ready {
                operation,
                writer_app,
                validator,
                files: super::ready::Files {
                    trust,
                    authority_target,
                    authority_key,
                    validator_signer: values.remove("--validator-signer-file").map(PathBuf::from),
                },
                client_id: crate::server::cloud_recovery::target_client_id(&source.target_file)
                    .map_err(|error| error.to_string())?,
                control: None,
            }
        }
        None if verb == "archive-target" => Command::ArchiveTarget {
            deployment: utf8("--deployment", required("--deployment")?)?,
        },
        None if verb == "deliver-writer-key" => Command::DeliverWriterKey {
            deployment: utf8("--deployment", required("--deployment")?)?,
            client_id: crate::server::cloud_recovery::target_client_id(&source.target_file)
                .map_err(|error| error.to_string())?,
        },
        None if verb == "seed-writer" => Command::SeedWriter {
            deployment: utf8("--deployment", required("--deployment")?)?,
        },
        None if verb == "bootstrap-writer" => {
            let operation = utf8("--operation", required("--operation")?)?;
            if !is_hex(&operation, 32) {
                return Err(usage("--operation must be 32 lowercase hex characters"));
            }
            Command::BootstrapWriter {
                operation,
                request: read_request(&PathBuf::from(required("--request-file")?))?,
                controller: None,
            }
        }
        None if verb == "approve-readers" => Command::ApproveReaders {
            request: read_request(&PathBuf::from(required("--request-file")?))?,
        },
        None if verb == "transfer-report" => Command::TransferReport {
            tenant: utf8("--tenant", required("--tenant")?)?,
            authority: connect(
                authority_files.ok_or_else(|| usage("--authority-target-file is required"))?,
            )?,
        },
        None if verb == "transfer" => match drv_args {
            Some(args) => {
                let drv = drv_request_of(args)?;
                Command::Transfer {
                    tenant: drv.tenant.clone(),
                    request: RequestSource::Drv(drv),
                    authority: connect(
                        authority_files
                            .ok_or_else(|| usage("--authority-target-file is required"))?,
                    )?,
                }
            }
            None => Command::Transfer {
                tenant: utf8("--tenant", required("--tenant")?)?,
                request: RequestSource::File(read_request(&PathBuf::from(required(
                    "--request-file",
                )?))?),
                authority: connect(
                    authority_files.ok_or_else(|| usage("--authority-target-file is required"))?,
                )?,
            },
        },
        // Connects nothing here: the verb reads both target files itself.
        None if verb == "campaign-binding" => {
            let (authority_target, authority_key) =
                authority_files.ok_or_else(|| usage("--authority-target-file is required"))?;
            Command::CampaignBinding {
                tenant: utf8("--tenant", required("--tenant")?)?,
                control_target: source.target_file.clone(),
                authority_target,
                authority_key,
            }
        }
        // The attempt is fresh and carries no execution label
        // (`worker::attempt_id(None)`): the live packet's grammar.
        None if verb == "transfer-stage" => Command::TransferStage {
            operation: match drv_args {
                Some(args) => OperationSource::Drv(drv_request_of(args)?),
                None => OperationSource::Flag(utf8("--operation", required("--operation")?)?),
            },
            attempt: super::worker::attempt_id(None)
                .map_err(|error| format!("{}: {}", error.code, error.message))?,
            authority: connect(
                authority_files.ok_or_else(|| usage("--authority-target-file is required"))?,
            )?,
        },
        None if verb == "work" => {
            let attempt = super::worker::attempt_id(aca_job)
                .map_err(|error| format!("{}: {}", error.code, error.message))?;
            match authority_files {
                // Checked above: a transfer's work names its operation, or
                // its request does (W6).
                Some(files) => Command::TransferWork {
                    work: match drv_args {
                        // W6: the staged run connects its own stores from
                        // these files when it runs (`DrvConnected`).
                        Some(DrvArgs {
                            flag: "--suffix-request",
                            n,
                            tenant,
                            evidence: (evidence_target, evidence_key),
                        }) => TransferWorkSource::Suffix(Box::new(
                            super::suffix_context::RequestedSuffix {
                                tenant,
                                n,
                                files: super::trusted_invocation::DrvFiles {
                                    control_target: source.target_file.clone(),
                                    control_key,
                                    object: source.object.clone(),
                                    authority_target: files.0.clone(),
                                    authority_key: files.1.clone(),
                                    evidence_target,
                                    evidence_key,
                                },
                            },
                        )),
                        Some(args) => TransferWorkSource::Drv(drv_request_of(args)?),
                        None => TransferWorkSource::Operation {
                            operation: utf8("--operation", required("--operation")?)?,
                            suffix: suffix.map(|flags| {
                                Box::new(flags.staged(
                                    &source.target_file,
                                    &source.object,
                                    control_key,
                                    &files,
                                ))
                            }),
                        },
                    },
                    attempt,
                    authority: connect(files)?,
                },
                None => Command::Work {
                    operation: values
                        .remove("--operation")
                        .map(|value| utf8("--operation", value))
                        .transpose()?,
                    attempt,
                    client_id: None,
                    preflight: None,
                },
            }
        }
        // Only `cancel` admits the authority flags.
        None => match authority_files {
            Some(files) => Command::TransferCancel {
                operation: utf8("--operation", required("--operation")?)?,
                request: read_request(&PathBuf::from(required("--request-file")?))?,
                authority: connect(files)?,
            },
            None => Command::Act {
                operation: utf8("--operation", required("--operation")?)?,
                request: read_request(&PathBuf::from(required("--request-file")?))?,
                verb,
            },
        },
    };
    let source = control_state::Source {
        shared_key_file: values.remove("--shared-key-file").map(PathBuf::from),
        ..source
    };
    Ok((command, source, admin_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    mod custody;
    mod legacy_goldens;
    mod transfer_verbs;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};
    use crate::server::control_state::Route;
    use crate::server::{BearerToken, credentials};
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const CONTROL: &str = "control/state.json";
    const PREFIX: &str = "tenant-operations";
    const TOKEN: &str = "tenant_deployment_admin_0123456789_ABCDEFGHIJKLMNOP";
    const ROUTED: &str = "fedcba9876543210fedcba9876543210";
    const NOW: u64 = 1_700_000_000_000;
    const PROFILE: &str = r#"{"resources":[{"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer","ownership":"owned","body":{"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}}}]}"#;
    const INIT: &str = r#"{"dimension":"from-approved-profile"}"#;
    const SECRET: &str = "archive-sas@3";

    /// `vlite-server tenant-deployment`'s command line, with its stdout
    /// lines discarded. libtest captures `print!`, not a write to
    /// `std::io::stdout()`, so a test that runs a command which writes a
    /// line (a transfer report, `work`'s drv forms, a campaign binding, a
    /// stage, d9-accept) never runs it through the stdout wrappers
    /// ([`tenant_deployment_command`] and [`run`]): the line would land in the
    /// test runner's own output. It runs it here, or through
    /// [`tenant_deployment_command_to`] or [`run_to`] with a sink or its own
    /// buffer.
    fn command_line(args: &[OsString]) -> Result<Value, String> {
        tenant_deployment_command_to(args, &mut std::io::sink())
    }

    fn sha(text: &str) -> String {
        sha256_hex(text.as_bytes())
    }

    fn create_request(key: &str, name: &str) -> Value {
        json!({
            "idempotency_key": key,
            "request": {
                "kind": "create",
                "name": name,
                "max_vectors": 1000,
                "writer_profile": sha(PROFILE),
                "initialization": sha(INIT),
                "resources": ["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],
                "secret_versions": [SECRET],
            },
            "contents": [PROFILE, INIT],
        })
    }

    struct Fixture {
        directory: tempfile::TempDir,
        memory: Arc<Memory>,
        service: Service,
        app: Router,
        /// Headers every request carries (e.g. `X-Forwarded-Proto`).
        headers: Vec<(&'static str, &'static str)>,
    }

    impl Fixture {
        fn deployments(&self) -> Deployments {
            Deployments::new(self.memory.clone(), CONTROL, PREFIX)
        }

        fn snapshot(&self) -> Snapshot {
            self.deployments().objects.read().unwrap().0
        }

        async fn call(
            &self,
            method: &str,
            path: &str,
            input: Option<Value>,
        ) -> (StatusCode, Value) {
            self.call_as(Some(TOKEN), method, path, input).await
        }

        async fn call_as(
            &self,
            token: Option<&str>,
            method: &str,
            path: &str,
            input: Option<Value>,
        ) -> (StatusCode, Value) {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json");
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            for (name, value) in &self.headers {
                request = request.header(*name, *value);
            }
            let body = input.map_or_else(Body::empty, |input| Body::from(input.to_string()));
            let response = self
                .app
                .clone()
                .oneshot(request.body(body).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            )
        }

        async fn create(&self, key: &str) -> Value {
            let (status, body) = self
                .call(
                    "POST",
                    "/v1/admin/tenant-deployments",
                    Some(create_request(key, "contoso")),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            body["operation"].clone()
        }

        async fn action(
            &self,
            operation: &Value,
            verb: &str,
            key: &str,
            extra: Value,
        ) -> (StatusCode, Value) {
            let mut input = json!({
                "idempotency_key": key,
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
                "expected_receipt": operation["receipt_digest"],
            });
            for (name, value) in extra.as_object().unwrap() {
                input[name] = value.clone();
            }
            let path = format!(
                "/v1/admin/tenant-deployment-operations/{}/{verb}",
                operation["operation_id"].as_str().unwrap()
            );
            self.call("POST", &path, Some(input)).await
        }
    }

    /// An authenticated server whose control state routes `ROUTED` shared,
    /// serving native HTTPS.
    fn fixture_with(configured: bool, token: Option<&str>) -> Fixture {
        fixture_over(configured, token, true, false)
    }

    /// [`fixture_with`] whose REST listener terminates TLS (`https`) or
    /// trusts a reverse proxy's `X-Forwarded-Proto` (`trusted_proxy`), as
    /// `ServerOptions` configures the dashboard accounts.
    fn fixture_over(
        configured: bool,
        token: Option<&str>,
        https: bool,
        trusted_proxy: bool,
    ) -> Fixture {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        store
            .create_with_id(None, ROUTED, "routed", None, "seed")
            .unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(
                Snapshot::import(&credentials, Some(&store))
                    .unwrap()
                    .with_directory(vec![Route::shared_for_test(ROUTED)]),
                NOW,
            )
            .unwrap();
        let mut service = Service::new(
            crate::Database::create_in_memory(1, crate::CreateOptions::default()).unwrap(),
        );
        let admin = Arc::get_mut(&mut service.admin).unwrap();
        admin.auth.lock().unwrap().admin = token.map(|token| BearerToken::new(token).unwrap());
        admin.tenants = Some(Arc::new(store));
        admin.audit_log = Some(Arc::new(audit::Log::open(directory.path()).unwrap()));
        admin.directory = Some(directory.path().to_owned());
        admin.users = Some(Arc::new(
            users::Accounts::load(
                directory.path(),
                &users::Settings {
                    idle: users::DEFAULT_IDLE,
                    lifetime: users::DEFAULT_LIFETIME,
                    https,
                    loopback_only: true,
                    trusted_proxy,
                },
            )
            .unwrap(),
        ));
        if configured {
            service = service.with_tenant_deployments(Arc::new(Deployments::new(
                memory.clone(),
                CONTROL,
                PREFIX,
            )));
        }
        let app = crate::server::configured_routes(service.clone());
        Fixture {
            directory,
            memory,
            service,
            app,
            headers: Vec::new(),
        }
    }

    fn fixture() -> Fixture {
        fixture_with(true, Some(TOKEN))
    }

    #[tokio::test]
    async fn first_reader_preview_requires_the_controller_and_rejects_bootstrap_inputs() {
        let f = fixture();
        let op = f.create("preview-writer").await;
        let id = op["operation_id"].as_str().unwrap();
        let path = format!("/v1/admin/tenant-deployment-operations/{id}/reader-plan");
        let reader = json!({
            "request_id":"abcdef01-2345-4678-8abc-0123456789ab",
            "identity":{
                "resource_id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
                "client_id":"11111111-2222-4333-8444-55555555abcd"
            },
            "environment_default_domain":"blue-1.westus2.azurecontainerapps.io",
            "min_replicas":1,"max_replicas":3,"capacity_bytes":1073741824
        });
        let before = f.memory.names();
        assert_eq!(
            f.call_as(None, "POST", &path, Some(reader.clone())).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (status, result) = f.call("POST", &path, Some(reader.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{result}");
        assert_eq!(result["error"]["code"], "reader_plan_unbound");
        let approve = format!("/v1/admin/tenant-deployment-operations/{id}/approve-readers");
        assert_eq!(
            f.call_as(None, "POST", &approve, Some(reader.clone()))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            f.call("POST", &approve, Some(reader.clone())).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        for key in [
            "step",
            "policy",
            "approval",
            "target",
            "validator",
            "acknowledgement",
        ] {
            let mut changed = reader.clone();
            changed[key] = json!({});
            let (status, result) = f.call("POST", &path, Some(changed)).await;
            assert!(status.is_client_error());
            assert_ne!(result["error"]["code"], "reader_plan_unbound");
        }
        assert_eq!(f.memory.names(), before);
    }

    /// ITEM-010: the REST `ready` takes only the writer and validator from
    /// the request; its stores come from the server's configuration, and
    /// without them it refuses before touching any.
    #[tokio::test]
    async fn rest_ready_uses_only_the_configured_ready_files() {
        let mut f = fixture();
        let operation = f.create("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let path = format!("/v1/admin/tenant-deployment-operations/{id}/ready");
        let app = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{}",
            super::super::aca::bound_app_name(&id, "writer").unwrap()
        );
        let input = json!({"writer_app": app, "validator": "abcdefgh2345"});

        let (status, body) = f.call_as(None, "POST", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        let (status, body) = f.call("POST", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(
            body["error"]["code"],
            "tenant_deployments_ready_not_configured"
        );
        // A request cannot name a file, nor a malformed writer or validator.
        for wrong in [
            json!({"writer_app": app, "validator": "abcdefgh2345", "gateway_trust_file": "x"}),
            json!({"writer_app": "writer", "validator": "abcdefgh2345"}),
            json!({"writer_app": app, "validator": "ABCDEFGH2345"}),
        ] {
            let (status, body) = f.call("POST", &path, Some(wrong)).await;
            assert!(status.is_client_error(), "{status} {body}");
            assert_ne!(
                body["error"]["code"],
                "tenant_deployments_ready_not_configured"
            );
        }

        let files = super::super::ready::Files {
            trust: f.directory.path().join("missing-trust.json"),
            authority_target: f.directory.path().join("missing-authority.json"),
            authority_key: None,
            validator_signer: None,
        };
        let control = control_state::Source {
            target_file: f.directory.path().join("control-target.json"),
            object: "control/state.json".into(),
            shared_key_file: None,
        };
        std::fs::write(
            &control.target_file,
            json!({"account": "contosoctl", "container": "control", "prefix": "ctl/"}).to_string(),
        )
        .unwrap();
        let deployments = f.deployments().with_ready(
            control.clone(),
            super::super::ready::Config::Files(files.clone()),
        );
        let expected = super::super::ready::ready(
            &deployments.ops,
            &control,
            &id,
            &app,
            "abcdefgh2345",
            &files,
            None,
            deployments.handoff.as_ref(),
            None,
        )
        .unwrap_err();
        f.service = f
            .service
            .clone()
            .with_tenant_deployments(Arc::new(deployments));
        f.app = crate::server::configured_routes(f.service.clone());
        let (status, body) = f.call("POST", &path, Some(input.clone())).await;
        assert_eq!(status, expected.status, "{body}");
        assert_eq!(body["error"]["code"], expected.code, "{body}");
        assert_ne!(status, StatusCode::OK);

        // `"ready":"installed"` names no files: only a generated encrypted
        // installer's create may derive its stores, so this plain create is
        // refused before any is contacted, and a request still names none.
        let deployments = f
            .deployments()
            .with_ready(control.clone(), super::super::ready::Config::Installed);
        f.service = f
            .service
            .clone()
            .with_tenant_deployments(Arc::new(deployments));
        f.app = crate::server::configured_routes(f.service.clone());
        let (status, body) = f.call("POST", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "ready_installer_unbound", "{body}");
        let mut named = input.clone();
        named["authority_target_file"] = json!("authority.json");
        let (status, body) = f.call("POST", &path, Some(named)).await;
        assert!(status.is_client_error(), "{status} {body}");
        assert_ne!(body["error"]["code"], "ready_installer_unbound", "{body}");

        // No fallback to the legacy target, even if it becomes unreadable.
        std::fs::remove_file(&control.target_file).unwrap();
        let deployments = f
            .deployments()
            .with_ready(control, super::super::ready::Config::Successor);
        f.service = f
            .service
            .clone()
            .with_tenant_deployments(Arc::new(deployments));
        f.app = crate::server::configured_routes(f.service.clone());
        let (status, body) = f.call("POST", &path, Some(input)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "ready_successor_unbound");
    }

    #[tokio::test]
    async fn create_reserves_a_non_routable_tenant_under_the_persisted_id() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let tenant = operation["tenant_id"].as_str().unwrap().to_owned();
        assert_eq!(operation["phase"], "reserved");
        assert_eq!(operation["kind"], "create");
        assert_eq!(operation["lifecycle_generation"], 1);
        assert_eq!(operation["observed"]["routed"], false);
        let snapshot = f.snapshot();
        assert!(
            snapshot.record_for(&tenant).is_none(),
            "no route is published"
        );
        assert!(matches!(
            snapshot.lifecycle(&tenant).map(|entry| &entry.slot),
            Some(Slot::Reserved {
                kind: Kind::Create,
                receipt: None,
                ..
            })
        ));
        let local = f.service.admin.tenants.as_ref().unwrap();
        assert_eq!(local.name(&tenant).as_deref(), Some("contoso"));
        let published = serde_json::to_value(&snapshot).unwrap();
        assert!(
            published["tenants"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"] == tenant.as_str() && t["name"] == "contoso"),
            "{published}"
        );
        // The legacy store reloads with the new tenant (committed to disk).
        let reloaded = tenants::Store::load(f.directory.path()).unwrap();
        assert_eq!(reloaded.name(&tenant).as_deref(), Some("contoso"));
        let audit = std::fs::read_to_string(f.directory.path().join("audit.jsonl")).unwrap();
        assert!(audit.contains("tenant_deployment_accepted"));
        assert!(audit.contains(&format!(
            "\"operation_id\":\"{}\"",
            operation["operation_id"].as_str().unwrap()
        )));
    }

    /// DD-009 CR-S5-L5: with tenant deployments configured, the legacy
    /// `DELETE /v1/admin/tenants/{id}` refuses a tenant the published
    /// control state marks as a DD-009 managed tenant (409
    /// `lifecycle_managed_tenant`) before it changes anything: the local
    /// tenant and the audit log are unchanged. A control state that cannot
    /// be read refuses too (503), and an unmarked tenant is still deleted.
    #[tokio::test]
    async fn dd009_admin_delete_refuses_a_managed_tenant_before_any_effect() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let tenant = operation["tenant_id"].as_str().unwrap().to_owned();
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        f.deployments()
            .objects
            .update(NOW, |current| {
                current.mark_writer_profile(
                    &tenant,
                    &id,
                    crate::server::authority::WriterProfile::DisposableV1,
                )
            })
            .unwrap();
        let audit = || std::fs::read_to_string(f.directory.path().join("audit.jsonl")).unwrap();
        let local = || tenants::Store::load(f.directory.path()).unwrap();
        let before = audit();
        let (status, body) = f
            .call("DELETE", &format!("/v1/admin/tenants/{tenant}"), None)
            .await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("lifecycle_managed_tenant")),
            "{body}"
        );
        assert_eq!(local().name(&tenant).as_deref(), Some("contoso"));
        assert_eq!(audit(), before);

        f.memory.fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
        let (status, body) = f
            .call("DELETE", &format!("/v1/admin/tenants/{ROUTED}"), None)
            .await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("control_state_unavailable")
            ),
            "{body}"
        );
        assert_eq!(local().name(ROUTED).as_deref(), Some("routed"));
        assert_eq!(audit(), before);

        let (status, body) = f
            .call("DELETE", &format!("/v1/admin/tenants/{ROUTED}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(local().name(ROUTED), None);
    }

    /// DD-009 CR-S5-L5: before the control state is published no tenant
    /// can be marked, so the legacy deletion is unchanged.
    #[tokio::test]
    async fn dd009_admin_delete_without_a_published_control_state_is_unchanged() {
        let f = fixture();
        f.memory.remove(CONTROL);
        let (status, body) = f
            .call("DELETE", &format!("/v1/admin/tenants/{ROUTED}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let local = tenants::Store::load(f.directory.path()).unwrap();
        assert_eq!(local.name(ROUTED), None);
    }

    #[tokio::test]
    async fn a_replayed_create_returns_the_same_operation_and_a_changed_one_is_refused() {
        let f = fixture();
        let first = f.create("onboard-contoso").await;
        let (status, again) = f
            .call(
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("onboard-contoso", "contoso")),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(again["duplicate"], true);
        assert_eq!(again["operation"]["operation_id"], first["operation_id"]);
        assert_eq!(again["operation"]["tenant_id"], first["tenant_id"]);
        assert_eq!(
            again["operation"]["lifecycle_generation"], 1,
            "no second reservation"
        );
        let tenants = f
            .service
            .admin
            .tenants
            .as_ref()
            .unwrap()
            .snapshot()
            .unwrap();
        assert_eq!(tenants.len(), 2, "one tenant per operation");
        let (status, body) = f
            .call(
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("onboard-contoso", "fabrikam")),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "operation_request_conflict");
    }

    #[tokio::test]
    async fn status_is_redacted() {
        let f = fixture();
        let operation = f.create("onboard-contoso-secret-key").await;
        let path = format!(
            "/v1/admin/tenant-deployment-operations/{}",
            operation["operation_id"].as_str().unwrap()
        );
        let (status, body) = f.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK);
        let text = body.to_string();
        for secret in [
            "onboard-contoso-secret-key",
            &sha("onboard-contoso-secret-key"),
            SECRET,
            PROFILE,
            TOKEN,
            "idempotency",
        ] {
            assert!(!text.contains(secret), "status leaks {secret}: {text}");
        }
        assert_eq!(body["operation"]["desired"]["secret_versions"], 1);
        assert_eq!(body["operation"]["desired"]["writer_profile"], sha(PROFILE));
        assert!(body.get("seed_review").is_none());
        let get = |query: &str| format!("{path}?{query}");
        let (status, denied) = f.call("GET", &get("seed_review=true"), None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{denied}");
        assert_eq!(denied["error"]["code"], "seed_review_unbound");
        assert!(denied.get("seed_review").is_none());
        assert_eq!(f.call("GET", &get("seed_review=false"), None).await.1, body);
        let (status, denied) = f.call("GET", &get("writer_review=true"), None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{denied}");
        assert_eq!(denied["error"]["code"], "writer_review_unbound");
        assert!(denied.get("writer_review").is_none());
        assert_eq!(
            f.call("GET", &get("writer_review=false"), None).await.1,
            body
        );
        let (status, denied) = f.call("GET", &get("capacity_review=true"), None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{denied}");
        assert_eq!(denied["error"]["code"], "capacity_review_unbound");
        assert!(denied.get("capacity_review").is_none());
        assert_eq!(
            f.call("GET", &get("capacity_review=false"), None).await.1,
            body
        );
        let (status, denied) = f.call("GET", &get("compute_review=true"), None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(denied["error"]["code"], "compute_review_unbound");
        assert!(denied.get("compute_review").is_none());
        assert_eq!(
            f.call("GET", &get("compute_review=false"), None).await.1,
            body
        );
        for query in [
            "seed_review=publish",
            "seed_review=true&seed_review=true",
            "seed_review=true&step=transfer",
            "writer_review=true&seed_review=true",
            "writer_review=true&writer_review=true",
            "writer_review=true&step=approve_writer",
            "writer_review=true&acknowledgement=accept",
            "writer_review=deliver",
            "capacity_review=true&seed_review=true",
            "capacity_review=true&writer_review=true",
            "capacity_review=true&capacity_review=true",
            "capacity_review=true&work_dir=/tmp",
            "capacity_review=measure",
            "compute_review=true&capacity_review=true",
            "compute_review=true&writer_review=true",
            "compute_review=true&seed_review=true",
            "compute_review=true&compute_review=true",
            "compute_review=true&environment=other",
            "compute_review=deploy",
        ] {
            let (status, denied) = f.call("GET", &get(query), None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(denied["error"]["code"], "invalid_query");
        }
        let (status, body) = f
            .call(
                "GET",
                "/v1/admin/tenant-deployment-operations/..%2Fcontents",
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    #[tokio::test]
    async fn actions_are_idempotent_and_generation_bound() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let (status, resumed) = f.action(&operation, "resume", "resume-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{resumed}");
        assert_eq!(resumed["action"], "resume");
        // A replay returns the stored result, even with stale tokens later.
        let (status, again) = f.action(&operation, "resume", "resume-1", json!({})).await;
        assert_eq!((status, &again), (StatusCode::OK, &resumed));
        // The same key for a different action request is refused.
        let (status, body) = f.action(&operation, "cancel", "resume-1", json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "action_request_conflict");
        // A stale generation is refused and not persisted.
        let mut stale = operation.clone();
        stale["lifecycle_generation"] = json!(0);
        let (status, body) = f.action(&stale, "cancel", "cancel-stale", json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "operation_generation_stale");
        let (status, body) = f
            .action(&operation, "cancel", "cancel-stale", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["phase"], "cancelled");
        // The stored cancel replays; a stale acknowledgement under a new key does not.
        let (status, replay) = f
            .action(&operation, "cancel", "cancel-stale", json!({}))
            .await;
        assert_eq!((status, &replay), (StatusCode::OK, &body));
        let (status, body) = f
            .action(&operation, "cancel", "cancel-again", json!({}))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "operation_generation_stale");
        let (status, body) = f
            .call("POST", "/v1/admin/tenant-deployment-operations/00000000000000000000000000000000/explode", Some(json!({
                "idempotency_key": "k", "expected_operation_generation": 0, "expected_lifecycle_generation": 0})))
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "tenant_deployment_action_unknown");
    }

    #[tokio::test]
    async fn cancel_seals_before_activation_and_requires_retirement_after() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let (status, cancelled) = f.action(&operation, "cancel", "cancel-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{cancelled}");
        let tenant = operation["tenant_id"].as_str().unwrap();
        assert!(matches!(
            f.snapshot().lifecycle(tenant).map(|entry| &entry.slot),
            Some(Slot::Released { .. })
        ));
        // Resubmitting the ended create does not reserve again.
        let (status, body) = f
            .call(
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("onboard-contoso", "contoso")),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["phase"], "cancelled");

        let operation = f.create("onboard-fabrikam").await;
        let deployments = f.deployments();
        let intent = deployments
            .ops
            .load(operation["operation_id"].as_str().unwrap())
            .unwrap()
            .intent;
        let route = Route {
            reader: None,
            ..Route::dedicated_for_test(&intent.tenant_id, 1)
        };
        activate(
            &deployments.ops,
            &deployments.objects,
            &intent,
            &route,
            &"ab".repeat(32),
            NOW,
        )
        .unwrap();
        let path = format!(
            "/v1/admin/tenant-deployment-operations/{}",
            intent.operation_id
        );
        let (_, current) = f.call("GET", &path, None).await;
        assert_eq!(current["operation"]["phase"], "activated");
        assert!(current["operation"]["receipt_digest"].is_string());
        let (status, body) = f
            .action(&current["operation"], "cancel", "cancel-2", json!({}))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "retirement_required");
        // Refused before persisting: the key is still free for another action.
        let (status, body) = f
            .action(&current["operation"], "resume", "cancel-2", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["phase"], "activated");
    }

    /// A cancel sealed whose release was never published leaves the slot
    /// reserved. Any admin's fresh cancel quoting the current tokens
    /// completes that release; once released it stays ended.
    #[tokio::test]
    async fn a_fresh_cancel_completes_a_sealed_cancellation_whose_release_failed() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let tenant = operation["tenant_id"].as_str().unwrap().to_owned();
        assert_eq!(operation["observed"]["release_pending"], false);
        // The first control-state write requests the cancellation; the
        // second, the release after the seal, is refused.
        f.memory.fault(Op::Put, CONTROL, Fault::Refuse, 1, 1);
        let (status, body) = f
            .action(&operation, "cancel", "cancel-lost", json!({}))
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(matches!(
            f.snapshot().lifecycle(&tenant).map(|entry| &entry.slot),
            Some(Slot::Reserved {
                cancellation_requested: true,
                receipt: None,
                ..
            })
        ));
        let path = format!("/v1/admin/tenant-deployment-operations/{id}");
        let (_, current) = f.call("GET", &path, None).await;
        let current = current["operation"].clone();
        assert_eq!(current["phase"], "cancelled");
        assert_eq!(current["observed"]["terminal"], true);
        assert_eq!(current["observed"]["reserved"], true);
        assert_eq!(current["observed"]["release_pending"], true);
        assert_eq!(
            current["next_step"],
            "cancel again to release the reservation"
        );
        let (status, body) = f
            .action(&operation, "cancel", "recover-stale", json!({}))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "operation_generation_stale");

        let (status, recovered) = f.action(&current, "cancel", "recover-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{recovered}");
        assert_eq!(recovered["operation"]["phase"], "cancelled");
        assert_eq!(recovered["operation"]["observed"]["reserved"], false);
        assert_eq!(recovered["operation"]["observed"]["release_pending"], false);
        assert_eq!(
            recovered["operation"]["next_step"],
            "none: the operation ended"
        );
        assert!(matches!(
            f.snapshot().lifecycle(&tenant).map(|entry| &entry.slot),
            Some(Slot::Released { operation_id, .. }) if *operation_id == id
        ));
        let audit = std::fs::read_to_string(f.directory.path().join("audit.jsonl")).unwrap();
        assert!(
            audit
                .lines()
                .any(|line| line.contains("tenant_deployment_action")
                    && line.contains(&id)
                    && line.contains("\"action\":\"cancel\"")),
            "{audit}"
        );
        // The lost attempt's exact resend reaches the same end.
        let (status, replay) = f
            .action(&operation, "cancel", "cancel-lost", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert_eq!(replay["operation"]["observed"]["reserved"], false);
        // Released: a further fresh cancel is ended, even with current tokens.
        let (status, body) = f
            .action(&recovered["operation"], "cancel", "recover-2", json!({}))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "operation_terminal");
    }

    /// An ended operation takes a cancel only to release its own slot
    /// after a sealed cancellation: never a released, replaced or
    /// withdrawn slot (none is held), a retirement or an activation.
    #[test]
    fn an_ended_cancel_only_releases_its_own_sealed_cancellation() {
        let request: ActionRequest = serde_json::from_value(json!({
            "idempotency_key": "k",
            "expected_operation_generation": 0,
            "expected_lifecycle_generation": 0,
        }))
        .unwrap();
        let payload = Payload::Retire {
            tenant_id: ROUTED.into(),
            expected_receipt: "a".repeat(64),
            reason: "test".into(),
            data_disposition: DataDisposition::Retain,
        };
        let reserved = |cancellation_requested| Slot::Reserved {
            operation_id: "a".repeat(32),
            kind: Kind::Retire,
            request_digest: "b".repeat(64),
            expected_route: None,
            cancellation_requested,
            receipt: None,
        };
        let cancelled = Some(&TerminalOutcome::Cancelled);
        available(
            Verb::Cancel,
            &request,
            &payload,
            cancelled,
            Some(&reserved(true)),
        )
        .unwrap();
        for (terminal, slot) in [
            (cancelled, None),
            (cancelled, Some(reserved(false))),
            (Some(&TerminalOutcome::Retired), Some(reserved(false))),
            (Some(&TerminalOutcome::Retired), Some(reserved(true))),
        ] {
            let error =
                available(Verb::Cancel, &request, &payload, terminal, slot.as_ref()).unwrap_err();
            assert_eq!(error.code, "operation_terminal");
        }
    }

    /// REG-008 (coordinator, 2026-12-02): the served OpenAPI names exactly
    /// the phases the status view can show, so a client can rely on its
    /// enum. `shown` is enumerated over every input: no terminal outcome
    /// and one of each (`listed` is exhaustive, so a new outcome does not
    /// compile until it is listed here), with every combination of the
    /// standing's eight flags, for no transfer and each transfer standing.
    #[test]
    fn the_served_operation_phases_are_exactly_those_rendered() {
        let receipt = crate::server::control_state::Receipt {
            operation_id: "a".repeat(32),
            request_digest: "b".repeat(64),
            generation: 2,
            route_digest: "c".repeat(64),
            lineage: 1,
            epoch: 1,
            proof_digest: "d".repeat(64),
        };
        let outcomes = [
            None,
            Some(TerminalOutcome::Succeeded { receipt }),
            Some(TerminalOutcome::Cancelled),
            Some(TerminalOutcome::Retired),
            Some(TerminalOutcome::Transferred {
                transfer_receipt: "e".repeat(64),
            }),
        ];
        let listed = |outcome: &TerminalOutcome| match outcome {
            TerminalOutcome::Succeeded { .. }
            | TerminalOutcome::Cancelled
            | TerminalOutcome::Retired
            | TerminalOutcome::Transferred { .. } => {}
        };
        outcomes.iter().flatten().for_each(listed);
        let transfers = std::iter::once(None).chain(TransferStanding::ALL.map(Some));
        let mut rendered = std::collections::BTreeSet::new();
        for transfer in transfers {
            for outcome in &outcomes {
                for bits in 0..1u8 << 7 {
                    for routed in [false, true] {
                        let flag = |n: u8| bits & (1 << n) != 0;
                        let standing = Standing {
                            create: flag(0),
                            pins_sets: flag(1),
                            reserved: flag(2),
                            cancelling: flag(3),
                            activated: flag(4),
                            withdrawn: flag(5),
                            release_pending: flag(6),
                            routed,
                            transfer,
                        };
                        rendered.insert(shown(outcome.as_ref(), standing).0);
                    }
                }
            }
        }
        let openapi: Value = serde_json::from_str(include_str!("../../openapi.json")).unwrap();
        let served: std::collections::BTreeSet<&str> = openapi["components"]["schemas"]
            ["TenantDeploymentOperation"]["properties"]["phase"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|phase| phase.as_str().unwrap())
            .collect();
        assert_eq!(served, rendered);
    }

    /// ITEM-024: the release-recovery contract the dashboard test and the
    /// browser fake also read; this pins it to the server's own rule.
    #[test]
    fn release_recovery_contract_cases_match_the_server_rule() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/ha/tenant-deployment-release-cases.json"
        ))
        .unwrap();
        let request: ActionRequest = serde_json::from_value(json!({
            "idempotency_key": "k",
            "expected_operation_generation": 0,
            "expected_lifecycle_generation": 0,
        }))
        .unwrap();
        let payload = Payload::Retire {
            tenant_id: ROUTED.into(),
            expected_receipt: "a".repeat(64),
            reason: "test".into(),
            data_disposition: DataDisposition::Retain,
        };
        let cases = cases["cases"].as_array().unwrap();
        assert!(cases.len() >= 8);
        for case in cases {
            let name = &case["name"];
            let terminal = match case["terminal"].as_str() {
                None => None,
                Some("cancelled") => Some(TerminalOutcome::Cancelled),
                Some("retired") => Some(TerminalOutcome::Retired),
                Some(other) => panic!("{name}: unknown terminal {other}"),
            };
            let slot = case["slot"].as_object().map(|slot| Slot::Reserved {
                operation_id: "a".repeat(32),
                kind: Kind::Retire,
                request_digest: "b".repeat(64),
                expected_route: None,
                cancellation_requested: slot["cancellation_requested"].as_bool().unwrap(),
                receipt: slot["receipt"].as_bool().unwrap().then(|| {
                    crate::server::control_state::Receipt {
                        operation_id: "a".repeat(32),
                        request_digest: "b".repeat(64),
                        generation: 2,
                        route_digest: "c".repeat(64),
                        lineage: 1,
                        epoch: 1,
                        proof_digest: "d".repeat(64),
                    }
                }),
            });
            assert_eq!(
                can_finish_cancel(terminal.as_ref(), slot.as_ref()),
                case["release_pending"].as_bool().unwrap(),
                "{name}"
            );
            let cancel = available(
                Verb::Cancel,
                &request,
                &payload,
                terminal.as_ref(),
                slot.as_ref(),
            )
            .map_or_else(|error| error.code.to_string(), |()| "ok".to_owned());
            assert_eq!(cancel, case["cancel"].as_str().unwrap(), "{name}");
        }
    }

    /// EPIC-005: an unreserved reader change or retirement is cancelled by
    /// withdrawing it (`request_cancel`); a create or a migration still
    /// needs to hold its reservation.
    #[test]
    fn cancel_without_a_reservation_withdraws_only_readers_and_retirements() {
        let request: ActionRequest = serde_json::from_value(json!({
            "idempotency_key": "k",
            "expected_operation_generation": 0,
            "expected_lifecycle_generation": 0,
        }))
        .unwrap();
        let withdrawable = [
            Payload::SetReaders {
                tenant_id: ROUTED.into(),
                fleet: Fleet::Absent {},
            },
            Payload::Retire {
                tenant_id: ROUTED.into(),
                expected_receipt: "a".repeat(64),
                reason: "test".into(),
                data_disposition: DataDisposition::Retain,
            },
        ];
        for payload in &withdrawable {
            available(Verb::Cancel, &request, payload, None, None).unwrap();
        }
        let held_first = [
            Payload::Create {
                name: "contoso".into(),
                max_vectors: None,
                writer_profile: "a".repeat(64),
                initialization: "a".repeat(64),
                resources: Vec::new(),
                secret_versions: Vec::new(),
                archive_target: None,
            },
            Payload::Migrate {
                tenant_id: ROUTED.into(),
                expected_source_route: "a".repeat(64),
                expected_source_lineage: 1,
                target_profile: "a".repeat(64),
                resources: Vec::new(),
                migration_profile: "a".repeat(64),
                verification_policy: "a".repeat(64),
                onboarding_policy: "a".repeat(64),
            },
        ];
        for payload in &held_first {
            let error = available(Verb::Cancel, &request, payload, None, None).unwrap_err();
            assert_eq!(error.code, "transition_unavailable");
        }
    }

    #[tokio::test]
    async fn unavailable_transitions_and_release_are_refused_before_persisting() {
        let f = fixture();
        let operation = f.create("onboard-contoso").await;
        let (status, body) = f
            .action(&operation, "rollback", "rollback", json!({}))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "transition_unavailable");
        // DD-002: delivery actions need their exact fields, then a seed.
        for verb in ["acknowledge-delivery", "replace-credentials"] {
            let (status, body) = f.action(&operation, verb, verb, json!({})).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{verb}");
            assert_eq!(body["error"]["code"], "operation_request_invalid");
        }
        let quoted = json!({"delivery_generation": 1, "credential_id": "abc"});
        let (status, body) = f
            .action(&operation, "acknowledge-delivery", "rollback", quoted)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "seed_unrecorded");
        let (status, body) = f
            .action(&operation, "release", "release-1", json!({}))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "irreversible_ack_required");
        let (status, body) = f
            .action(
                &operation,
                "release",
                "release-2",
                json!({"ack_irreversible": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "transition_unavailable");
        // Nothing was persisted: the same keys may carry another action.
        let (status, body) = f.action(&operation, "resume", "release-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Generic resume never released the reservation.
        assert_eq!(body["operation"]["phase"], "reserved");
    }

    // ------------------------------------------- ITEM-010 / DD-002 delivery

    const LINEAGE: u64 = 0x77;
    const DAY: u64 = 24 * 3600 * 1000;

    fn delivery_grant() -> Value {
        json!({
            "name": "contoso-initial",
            "operations": ["read", "search", "write"],
            "expires_unix_ms": now() + 30 * DAY,
        })
    }

    fn secret_of(token: &str) -> &str {
        let rest = token.strip_prefix(credentials::TOKEN_PREFIX).unwrap();
        rest.split_once('_').unwrap().1
    }

    fn id_of(token: &str) -> &str {
        let rest = token.strip_prefix(credentials::TOKEN_PREFIX).unwrap();
        rest.split_once('_').unwrap().0
    }

    impl Fixture {
        async fn status(&self, operation_id: &str) -> Value {
            let path = format!("/v1/admin/tenant-deployment-operations/{operation_id}");
            let (status, body) = self.call("GET", &path, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["operation"].clone()
        }

        /// A reserved create whose seed a worker recorded, as re-read.
        async fn seeded(&self, key: &str) -> Value {
            let operation = self.create(key).await;
            let id = operation["operation_id"].as_str().unwrap();
            let ops = self.deployments().ops;
            ops.claim(id, "worker-a", None).unwrap();
            let seed = Seed {
                lineage: LINEAGE,
                digest: sha256_hex(b"seed"),
            };
            ops.record_seed(id, &ops.fence_now(id, "worker-a"), &seed)
                .unwrap();
            self.status(id).await
        }

        /// Fails if `needle` occurs in any stored object or any file under
        /// the admin directory (the audit log included).
        fn assert_nowhere(&self, needle: &str) {
            for name in self.memory.names() {
                let bytes = self.memory.raw(&name).unwrap();
                assert!(
                    !String::from_utf8_lossy(&bytes).contains(needle),
                    "plaintext in object {name}"
                );
            }
            let mut pending = vec![self.directory.path().to_owned()];
            while let Some(dir) = pending.pop() {
                for entry in std::fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        pending.push(path);
                    } else if let Ok(bytes) = std::fs::read(&path) {
                        assert!(
                            !String::from_utf8_lossy(&bytes).contains(needle),
                            "plaintext in file {}",
                            path.display()
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn an_application_key_requires_a_released_writer_and_https() {
        for https in [false, true] {
            let rest = fixture_over(true, Some(TOKEN), https, false);
            let op = rest.seeded("before-activation").await;
            let before = rest.memory.names();
            let (status, body) = rest
                .action(
                    &op,
                    "issue-application-key",
                    "customer",
                    json!({"grant":delivery_grant()}),
                )
                .await;
            let (expected, code) = if https {
                (StatusCode::CONFLICT, "application_key_unavailable")
            } else {
                (StatusCode::FORBIDDEN, "insecure_transport")
            };
            assert_eq!(status, expected, "{}", body["error"]);
            assert_eq!(body["error"]["code"], code);
            assert!(body.get("token").is_none());
            assert_eq!(rest.memory.names(), before);
        }
    }

    /// DD-002: one authenticated HTTPS response carries the plaintext; the
    /// stored action result, the delivery record, the view and the audit log
    /// hold none of it, and a retry never mints another.
    #[tokio::test]
    async fn issue_credentials_delivers_the_token_once_in_the_admin_response() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let (id, tenant) = (
            operation["operation_id"].as_str().unwrap().to_owned(),
            operation["tenant_id"].as_str().unwrap().to_owned(),
        );
        assert_eq!(operation["observed"]["credential_delivery"], Value::Null);
        let grant = json!({"grant": delivery_grant()});
        let (status, body) = f
            .action(&operation, "issue-credentials", "issue-1", grant.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = body["token"].as_str().unwrap().to_owned();
        let credential = id_of(&token).to_owned();
        assert_eq!(
            body["delivery"],
            json!({"generation": 1, "credential_id": credential, "acknowledged": false, "revoked": []})
        );
        assert_eq!(body["operation"]["phase"], "reserved");
        assert_eq!(body["operation"]["observed"]["routed"], false);
        assert_eq!(
            body["operation"]["observed"]["credential_delivery"],
            json!({"generation": 1, "credential_id": credential, "acknowledged": false})
        );
        // Hash-only, bound to the tenant and seeded lineage, route absent.
        let snapshot = f.snapshot();
        assert!(snapshot.record_for(&tenant).is_none());
        assert!(snapshot.records_publication(&tenant, &id, 1, &credential, &[]));
        assert_eq!(
            snapshot.live_credential(&credential, now()),
            Some((Some(tenant.clone()), LINEAGE))
        );
        f.assert_nowhere(secret_of(&token));
        // A replay returns the stored result: no plaintext, no new mint.
        let (status, replay) = f
            .action(&operation, "issue-credentials", "issue-1", grant.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert!(replay.get("token").is_none(), "{replay}");
        assert_eq!(replay["delivery"], body["delivery"]);
        // Another key cannot reissue either.
        let (status, again) = f
            .action(&operation, "issue-credentials", "issue-2", grant)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{again}");
        assert_eq!(again["error"]["code"], "delivery_candidate_exists");
        assert!(!again.to_string().contains(secret_of(&token)));
        let delivery = f.deployments().ops.delivery(&id).unwrap().unwrap();
        assert_eq!(
            (delivery.generation, delivery.credential_id.as_str()),
            (1, credential.as_str())
        );
        f.assert_nowhere(secret_of(&token));
    }

    /// DD-002: the grant is explicit and bounded, the seed must be recorded,
    /// and only an administrator of an open, reserved create may issue.
    #[tokio::test]
    async fn issue_credentials_needs_an_explicit_grant_a_seed_and_an_administrator() {
        let f = fixture();
        let unseeded = f.create("onboard-unseeded").await;
        let grant = json!({"grant": delivery_grant()});
        let (status, body) = f
            .action(
                &unseeded,
                "issue-credentials",
                "issue-unseeded",
                grant.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "seed_unrecorded");

        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        // No default grant: absent, or broader than the 365-day maximum.
        let (status, body) = f
            .action(&operation, "issue-credentials", "issue-nogrant", json!({}))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "operation_request_invalid");
        let mut long = delivery_grant();
        long["expires_unix_ms"] = json!(now() + 366 * DAY);
        let (status, body) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-long",
                json!({"grant": long}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let mut unknown = delivery_grant();
        unknown["tenant_id"] = json!(ROUTED);
        let (status, _) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-unknown",
                json!({"grant": unknown}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        // Delivery fields belong to other verbs.
        let (status, _) = f
            .action(&operation, "cancel", "cancel-grant", grant.clone())
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(f.deployments().ops.delivery(&id).unwrap().is_none());

        // Only the administrator: read-only and unauthenticated are refused.
        let reader = "tenant_deployment_reader_0123456789_ABCDEFGHIJ";
        f.service.admin.auth.lock().unwrap().read_only = Some(BearerToken::new(reader).unwrap());
        let path = format!("/v1/admin/tenant-deployment-operations/{id}/issue-credentials");
        let mut input = json!({
            "idempotency_key": "issue-reader",
            "expected_operation_generation": operation["operation_generation"],
            "expected_lifecycle_generation": operation["lifecycle_generation"],
            "grant": delivery_grant(),
        });
        let (status, body) = f
            .call_as(Some(reader), "POST", &path, Some(input.clone()))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let (status, _) = f.call_as(None, "POST", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let open = fixture_with(true, None);
        input["idempotency_key"] = json!("issue-open");
        let (status, body) = open.call_as(None, "POST", &path, Some(input)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert!(f.deployments().ops.delivery(&id).unwrap().is_none());

        // A cancelled create issues nothing.
        let (status, body) = f.action(&operation, "cancel", "cancel-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, body) = f
            .action(&body["operation"], "issue-credentials", "issue-late", grant)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "operation_terminal");
        assert!(f.deployments().ops.delivery(&id).unwrap().is_none());
    }

    /// DD-002: acknowledgement quotes the exact generation and credential ID
    /// the view publishes; activation's `delivered` follows it.
    #[tokio::test]
    async fn acknowledge_delivery_needs_the_exact_published_generation_and_id() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let (status, issued) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let credential = issued["delivery"]["credential_id"].clone();
        let (status, body) = f
            .action(&operation, "acknowledge-delivery", "ack-0", json!({}))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        for (key, generation, credential_id) in [
            ("ack-gen", json!(2), credential.clone()),
            ("ack-id", json!(1), json!("not-the-candidate")),
        ] {
            let quoted = json!({"delivery_generation": generation, "credential_id": credential_id});
            let (status, body) = f
                .action(&operation, "acknowledge-delivery", key, quoted)
                .await;
            assert_eq!(status, StatusCode::CONFLICT, "{key}: {body}");
            assert_eq!(body["error"]["code"], "delivery_stale");
        }
        assert_eq!(
            f.deployments().ops.delivered(&id).unwrap_err().code,
            "credential_delivery_unacknowledged"
        );
        let quoted = json!({"delivery_generation": 1, "credential_id": credential});
        let (status, body) = f
            .action(&operation, "acknowledge-delivery", "ack-1", quoted.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.get("token").is_none());
        assert_eq!(body["delivery"]["acknowledged"], true);
        assert_eq!(
            body["operation"]["observed"]["credential_delivery"]["acknowledged"],
            true
        );
        f.deployments().ops.delivered(&id).unwrap();
        // Still unrouted: acknowledgement does not activate (OD-005).
        assert_eq!(body["operation"]["phase"], "reserved");
        assert_eq!(body["operation"]["observed"]["routed"], false);
        // An acknowledged candidate is never replaced.
        let replace = json!({
            "delivery_generation": 1, "credential_id": credential,
            "ack_irreversible": true, "grant": delivery_grant(),
        });
        let (status, body) = f
            .action(&operation, "replace-credentials", "replace-1", replace)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "delivery_stale");
        assert!(body.get("token").is_none());
    }

    #[tokio::test]
    async fn cli_acknowledges_only_the_published_delivery_without_routing() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let (status, issued) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let credential = issued["delivery"]["credential_id"].clone();
        let deployments = f.deployments();
        let store = f.service.admin.tenants.as_ref().unwrap();
        let command = |key: &str, generation: u64| Command::Act {
            operation: id.clone(),
            verb: "acknowledge-delivery".to_owned(),
            request: serde_json::to_vec(&json!({
                "idempotency_key": key,
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
                "expected_receipt": operation["receipt_digest"],
                "delivery_generation": generation,
                "credential_id": credential,
            }))
            .unwrap(),
        };
        let error = run(&deployments, store, None, command("cli-stale", 2), now()).unwrap_err();
        assert_eq!(error.code, "delivery_stale");
        assert_eq!(
            deployments.ops.delivered(&id).unwrap_err().code,
            "credential_delivery_unacknowledged"
        );
        let result = run(&deployments, store, None, command("cli-ack", 1), now()).unwrap();
        assert_eq!(result["delivery"]["acknowledged"], true);
        assert_eq!(result["operation"]["observed"]["routed"], false);
        assert!(result.get("token").is_none());
        deployments.ops.delivered(&id).unwrap();
        let replay = run(&deployments, store, None, command("cli-ack", 1), now()).unwrap();
        assert_eq!(replay["delivery"], result["delivery"]);
        assert!(replay.get("token").is_none());
    }

    /// DD-002: a lost, unacknowledged token is replaced only by quoting it
    /// and acknowledging its revocation; the replacement is delivered once.
    #[tokio::test]
    async fn replace_credentials_explicitly_revokes_the_unacknowledged_generation() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let (id, tenant) = (
            operation["operation_id"].as_str().unwrap().to_owned(),
            operation["tenant_id"].as_str().unwrap().to_owned(),
        );
        let (status, issued) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let lost = issued["token"].as_str().unwrap().to_owned();
        let old = id_of(&lost).to_owned();
        let mut replace = json!({
            "delivery_generation": 1, "credential_id": old, "grant": delivery_grant(),
        });
        let (status, body) = f
            .action(
                &operation,
                "replace-credentials",
                "replace-noack",
                replace.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "irreversible_ack_required");
        replace["ack_irreversible"] = json!(true);
        let mut wrong = replace.clone();
        wrong["credential_id"] = json!("someone-else");
        let (status, body) = f
            .action(&operation, "replace-credentials", "replace-wrong", wrong)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "delivery_stale");
        let mut nogrant = replace.clone();
        nogrant.as_object_mut().unwrap().remove("grant");
        let (status, _) = f
            .action(
                &operation,
                "replace-credentials",
                "replace-nogrant",
                nogrant,
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            f.deployments()
                .ops
                .delivery(&id)
                .unwrap()
                .unwrap()
                .generation,
            1
        );

        let (status, body) = f
            .action(
                &operation,
                "replace-credentials",
                "replace-1",
                replace.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = body["token"].as_str().unwrap().to_owned();
        let new = id_of(&token).to_owned();
        assert_ne!(new, old);
        assert_eq!(
            body["delivery"],
            json!({"generation": 2, "credential_id": new, "acknowledged": false, "revoked": [old]})
        );
        let snapshot = f.snapshot();
        assert_eq!(
            snapshot.live_credential(&old, now()),
            None,
            "the lost token is revoked"
        );
        assert_eq!(
            snapshot.live_credential(&new, now()),
            Some((Some(tenant.clone()), LINEAGE))
        );
        assert!(snapshot.records_publication(&tenant, &id, 2, &new, std::slice::from_ref(&old)));
        assert!(snapshot.record_for(&tenant).is_none());
        f.assert_nowhere(secret_of(&lost));
        f.assert_nowhere(secret_of(&token));
        // Retries never reissue: the replay is redacted, a new key is stale.
        let (status, replay) = f
            .action(
                &operation,
                "replace-credentials",
                "replace-1",
                replace.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert!(replay.get("token").is_none());
        let (status, body) = f
            .action(&operation, "replace-credentials", "replace-2", replace)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "delivery_stale");
        // The revoked generation can no longer be acknowledged.
        let (status, _) = f
            .action(
                &operation,
                "acknowledge-delivery",
                "ack-old",
                json!({"delivery_generation": 1, "credential_id": old}),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, body) = f
            .action(
                &operation,
                "acknowledge-delivery",
                "ack-new",
                json!({"delivery_generation": 2, "credential_id": new}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        f.deployments().ops.delivered(&id).unwrap();
    }

    /// DD-002: an action accepted but never finished (its result write was
    /// lost) is applied again on replay, and that re-apply is refused by the
    /// delivery record: a retry never mints a second token.
    #[tokio::test]
    async fn a_lost_finish_never_reissues_the_candidate() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let grant = json!({"grant": delivery_grant()});
        let (status, issued) = f
            .action(&operation, "issue-credentials", "issue-1", grant.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let ops = f.deployments().ops;
        let actions: Vec<String> = f
            .memory
            .names()
            .into_iter()
            .filter(|name| name.contains(&id) && name.contains("/actions/"))
            .collect();
        assert_eq!(actions.len(), 1, "{actions:?}");
        let (bytes, etag) = ops.get(&actions[0]).unwrap().unwrap();
        let mut record: Value = serde_json::from_slice(&bytes).unwrap();
        record.as_object_mut().unwrap().remove("result").unwrap();
        ops.store
            .put(
                &actions[0],
                &serde_json::to_vec(&record).unwrap(),
                Cond::Match(&etag),
            )
            .unwrap();
        let (status, body) = f
            .action(&operation, "issue-credentials", "issue-1", grant)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "delivery_candidate_exists");
        assert!(body.get("token").is_none());
        let delivery = ops.delivery(&id).unwrap().unwrap();
        assert_eq!(delivery.generation, 1);
        assert_eq!(
            delivery.credential_id,
            issued["delivery"]["credential_id"].as_str().unwrap()
        );
    }

    /// A create whose retained writer profile carries the DD-001
    /// `seed_configuration` and whose manifest is the strict empty one, so
    /// the real seed engine can seed it.
    async fn seedable(f: &Fixture, key: &str, name: &str) -> Value {
        const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-a-writer";
        const EMPTY: &str = r#"{"mode":"empty"}"#;
        let profile = json!({
            "resources": [{
                "id": WRITER,
                "ownership": "owned",
                "body": {"location": "westus2", "properties": {
                    "environmentId": "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env",
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {
                        "containers": [{"name": "vlite", "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000", "resources": {"cpu": 0.5, "memory": "1Gi"}}],
                        "scale": {"minReplicas": 1, "maxReplicas": 1}
                    }
                }}
            }],
            "seed_configuration": {"dimensions": 3, "encryption": {"mode": "none"}},
        })
        .to_string();
        let request = json!({
            "idempotency_key": key,
            "request": {
                "kind": "create",
                "name": name,
                "max_vectors": 1000,
                "writer_profile": sha(&profile),
                "initialization": sha(EMPTY),
                "resources": [WRITER],
                "secret_versions": [SECRET],
            },
            "contents": [profile, EMPTY],
        });
        let (status, body) = f
            .call("POST", "/v1/admin/tenant-deployments", Some(request))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        body["operation"].clone()
    }

    /// ITEM-010 local end-to-end: the real offline seed engine creates the
    /// create's VLite database and create-only receipt from its retained
    /// writer profile, `seed::seed_create` journals the receipt's seed in
    /// the operation store the admin routes read, and the admin REST
    /// actions issue and acknowledge a candidate bound to the receipt's
    /// lineage. A crash before the durable receipt is refused and leaves
    /// issuance at `seed_unrecorded`; a crash after it is journaled on
    /// rerun; a changed database is refused. Activation still refuses
    /// without a qualified clock proof (OD-005): no route is published.
    /// Nothing here records a seed, issues a credential or proves readiness
    /// by hand.
    #[tokio::test]
    async fn a_real_seed_receipt_drives_delivery_and_activation_still_refuses() {
        use super::super::seed::{self, SeedConfig};
        let f = fixture();
        let ops = f.deployments().ops;
        let grant = json!({"grant": delivery_grant()});
        let files = |dir: &std::path::Path, id: &str| {
            (
                dir.join(format!("{id}.vlite")),
                dir.join(format!("{id}.seed-receipt.json")),
            )
        };

        // Crash before the receipt is durable: the database is preserved
        // and refused, nothing is journaled, so nothing can be issued.
        let lost = seedable(&f, "onboard-fabrikam", "fabrikam").await;
        let lost_id = lost["operation_id"].as_str().unwrap().to_owned();
        ops.claim(&lost_id, "worker-a", None).unwrap();
        let lost_dir = tempfile::tempdir().unwrap();
        let config = SeedConfig::from_loaded(&ops.load(&lost_id).unwrap()).unwrap();
        seed::seed(lost_dir.path(), &lost_id, &config, None).unwrap();
        let (database, receipt) = files(lost_dir.path(), &lost_id);
        std::fs::remove_file(&receipt).unwrap();
        let bytes = std::fs::read(&database).unwrap();
        for _ in 0..2 {
            let error = seed::seed_create(
                &ops,
                &lost_id,
                &ops.fence_now(&lost_id, "worker-a"),
                lost_dir.path(),
                None,
            )
            .unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(std::fs::read(&database).unwrap(), bytes);
            assert!(!receipt.exists());
        }
        assert_eq!(recorded_seed(&ops.journal(&lost_id).unwrap()), None);
        let lost = f.status(&lost_id).await;
        let (status, body) = f
            .action(&lost, "issue-credentials", "issue-lost", grant.clone())
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "seed_unrecorded");
        assert!(ops.delivery(&lost_id).unwrap().is_none());

        // Crash after the durable receipt, before the journal step: still
        // unissuable until the rerun journals the verified receipt.
        let operation = seedable(&f, "onboard-contoso", "contoso").await;
        let (id, tenant) = (
            operation["operation_id"].as_str().unwrap().to_owned(),
            operation["tenant_id"].as_str().unwrap().to_owned(),
        );
        ops.claim(&id, "worker-a", None).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let config = SeedConfig::from_loaded(&ops.load(&id).unwrap()).unwrap();
        let made = seed::seed(dir.path(), &id, &config, None).unwrap();
        let operation = f.status(&id).await;
        let (status, body) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-early",
                grant.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "seed_unrecorded");
        let journaled =
            seed::seed_create(&ops, &id, &ops.fence_now(&id, "worker-a"), dir.path(), None)
                .unwrap();
        assert_eq!(journaled, made);
        assert_eq!(recorded_seed(&ops.journal(&id).unwrap()), Some(made.seed()));
        let journal = ops.journal(&id).unwrap();
        assert_eq!(
            seed::seed_create(&ops, &id, &ops.fence_now(&id, "worker-a"), dir.path(), None)
                .unwrap(),
            made
        );
        assert_eq!(ops.journal(&id).unwrap(), journal);
        let (database, _) = files(dir.path(), &id);
        let db = crate::Database::open(&database).unwrap();
        assert_eq!(db.lineage(), Some(made.lineage));
        drop(db);
        assert_eq!(seed::verify(dir.path(), &id, &config, None).unwrap(), made);

        // Issuance over the admin route binds the candidate to the
        // receipt's lineage; a replay never reissues the token.
        let operation = f.status(&id).await;
        let (status, issued) = f
            .action(&operation, "issue-credentials", "issue-1", grant.clone())
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let token = issued["token"].as_str().unwrap().to_owned();
        let credential = id_of(&token).to_owned();
        let snapshot = f.snapshot();
        assert_eq!(
            snapshot.live_credential(&credential, now()),
            Some((Some(tenant.clone()), made.lineage))
        );
        assert!(snapshot.records_publication(&tenant, &id, 1, &credential, &[]));
        let (status, replay) = f
            .action(&operation, "issue-credentials", "issue-1", grant)
            .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert!(replay.get("token").is_none(), "{replay}");

        // Acknowledgement validates the published, live candidate.
        let quoted = json!({"delivery_generation": 1, "credential_id": credential});
        let (status, body) = f
            .action(&operation, "acknowledge-delivery", "ack-1", quoted)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let delivered = ops.delivered(&id).unwrap();
        assert_eq!(
            (delivered.credential_id.as_str(), delivered.generation),
            (credential.as_str(), 1)
        );

        // A changed database no longer matches its receipt: refused, the
        // journal is unchanged and nothing is re-seeded.
        let journal = ops.journal(&id).unwrap();
        let original = std::fs::read(&database).unwrap();
        let mut changed = original.clone();
        changed.push(0);
        std::fs::write(&database, &changed).unwrap();
        assert_eq!(
            seed::verify(dir.path(), &id, &config, None)
                .unwrap_err()
                .code,
            "seed_artifact_unverified"
        );
        let error = seed::seed_create(&ops, &id, &ops.fence_now(&id, "worker-a"), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(std::fs::read(&database).unwrap(), changed);
        assert_eq!(ops.journal(&id).unwrap(), journal);
        std::fs::write(&database, &original).unwrap();

        // Activation needs a readiness proof, and without a qualified clock
        // proof (OD-005) none can be made, whatever is observed.
        let intent = intent_of(&f, &id);
        let route = Route {
            reader: None,
            lineage: made.lineage,
            ..Route::dedicated_for_test(&tenant, 1)
        };
        let readiness = Readiness {
            archive_manifest_sha256: "1".repeat(64),
            writer: aca::Observed {
                owner: Some(format!("{}:{tenant}", aca::OWNER_TAG)),
                config_digest: sha("writer"),
                succeeded: true,
                revisions: aca::Revisions::Complete(Vec::new()),
                mounts: false,
            },
            policy_generation_required: 1,
            policy_generation_observed: 1,
            served: Served::for_test(&format!("writer-{tenant}.internal"), 1),
            projection_generation: 0,
            authenticated: false,
            route,
        };
        let authority =
            crate::server::authority::AuthorityStore::new(f.memory.clone(), "target/".into());
        let error = prove(&ops, &authority, &intent, &readiness, None).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "projection_freshness_unproven"
            )
        );
        let operation = f.status(&id).await;
        assert_eq!(operation["phase"], "reserved");
        assert_eq!(operation["observed"]["routed"], false);
        assert!(f.snapshot().record_for(&tenant).is_none());
        assert!(ops.terminal(&id).unwrap().is_none());
        f.assert_nowhere(secret_of(&token));
    }

    /// Runs `between` once, inside the minting action, after its view
    /// publication and before its response is assembled: just before the
    /// first delivery-record read that follows the control-state write.
    fn after_publication(f: &Fixture, between: impl FnOnce() + Send + 'static) {
        let memory = f.memory.clone();
        f.memory.hook(Op::Put, CONTROL, move || {
            memory.hook(Op::Get, "delivery.json", between);
        });
    }

    fn intent_of(f: &Fixture, id: &str) -> Intent {
        f.deployments().ops.load(id).unwrap().intent
    }

    fn direct_grant() -> super::super::CandidateGrant {
        super::super::CandidateGrant {
            name: "contoso-other".into(),
            operations: vec!["read".into()],
            graphs: None,
            expires_unix_ms: now() + 30 * DAY,
        }
    }

    /// Reviewer finding: the token of a candidate that a concurrent
    /// replacement, a replacement's record alone, or a cancellation
    /// superseded after its publication is dropped (409
    /// `candidate_superseded`), never paired with the newer candidate's ID
    /// and generation nor handed out once revoked; a replay mints nothing.
    #[tokio::test]
    async fn a_token_superseded_before_its_response_is_never_returned() {
        for case in ["replace", "record", "cancel"] {
            let f = fixture();
            let operation = f.seeded("onboard-contoso").await;
            let id = operation["operation_id"].as_str().unwrap().to_owned();
            let tenant = operation["tenant_id"].as_str().unwrap().to_owned();
            let intent = intent_of(&f, &id);
            let deployments = f.deployments();
            let other = Arc::new(std::sync::Mutex::new(None::<String>));
            let slot = other.clone();
            after_publication(&f, move || {
                let (ops, objects) = (&deployments.ops, &deployments.objects);
                match case {
                    "replace" => {
                        let minted = super::super::replace_published_candidate(
                            ops,
                            objects,
                            &intent,
                            1,
                            &direct_grant(),
                            now(),
                        )
                        .unwrap();
                        let (token, _) = minted.deliver(ops, objects, &intent, now()).unwrap();
                        *slot.lock().unwrap() = Some(token);
                    }
                    "record" => {
                        ops.replace_candidate(&intent.operation_id, 1, "zzzzzzzzzzzz")
                            .unwrap();
                    }
                    _ => request_cancel(ops, objects, &intent, now()).unwrap(),
                }
            });
            let grant = json!({"grant": delivery_grant()});
            let (status, body) = f
                .action(&operation, "issue-credentials", "issue-1", grant.clone())
                .await;
            assert_eq!(status, StatusCode::CONFLICT, "{case}: {body}");
            assert_eq!(body["error"]["code"], "candidate_superseded", "{case}");
            assert!(body.get("token").is_none(), "{case}: {body}");
            let delivery = f.deployments().ops.delivery(&id).unwrap().unwrap();
            let first = if case == "cancel" {
                assert_eq!(delivery.generation, 1);
                delivery.credential_id.clone()
            } else {
                assert_eq!(delivery.generation, 2, "{case}");
                delivery.revoked[0].clone()
            };
            let snapshot = f.snapshot();
            if case != "record" {
                assert_eq!(snapshot.live_credential(&first, now()), None, "{case}");
            }
            if case == "replace" {
                let token = other.lock().unwrap().clone().unwrap();
                assert_eq!(id_of(&token), delivery.credential_id);
                assert!(snapshot.authenticate(&token, now()).is_ok());
                assert_eq!(
                    snapshot.live_credential(&delivery.credential_id, now()),
                    Some((Some(tenant.clone()), LINEAGE))
                );
                f.assert_nowhere(secret_of(&token));
            }
            // A replay re-applies and is refused: nothing is minted again.
            let (status, replay) = f
                .action(&operation, "issue-credentials", "issue-1", grant)
                .await;
            assert_eq!(status, StatusCode::CONFLICT, "{case}: {replay}");
            assert!(replay.get("token").is_none(), "{case}: {replay}");
            assert_eq!(
                f.deployments().ops.delivery(&id).unwrap().unwrap(),
                delivery,
                "{case}"
            );
        }
    }

    /// Review finding: `deliver` reads the delivery record, then the control
    /// state last as its final validation. A cancellation just before either
    /// read, after the operation view, revokes the token while leaving the
    /// delivery record unchanged; it is still caught and the token dropped.
    /// A replacement recorded after the delivery read but not yet published
    /// at the final read is the documented race after that point: the token
    /// is returned with the generation it was published as, and the
    /// acknowledgement of that superseded generation is refused.
    #[tokio::test]
    async fn a_cancellation_before_the_final_control_read_drops_the_token() {
        for case in [
            "cancel-before-delivery",
            "cancel-before-control",
            "record-before-control",
        ] {
            let f = fixture();
            let operation = f.seeded("onboard-contoso").await;
            let id = operation["operation_id"].as_str().unwrap().to_owned();
            let intent = intent_of(&f, &id);
            let deployments = f.deployments();
            let change = move || {
                let (ops, objects) = (&deployments.ops, &deployments.objects);
                if case == "record-before-control" {
                    ops.replace_candidate(&intent.operation_id, 1, "zzzzzzzzzzzz")
                        .unwrap();
                } else {
                    request_cancel(ops, objects, &intent, now()).unwrap();
                }
            };
            // After the publication the operation view reads the delivery
            // record first; `deliver` reads it second, then the control state.
            let memory = f.memory.clone();
            after_publication(&f, move || {
                let inner = memory.clone();
                memory.hook(Op::Get, "delivery.json", move || {
                    if case == "cancel-before-delivery" {
                        change();
                    } else {
                        inner.hook(Op::Get, CONTROL, change);
                    }
                });
            });
            let (status, body) = f
                .action(
                    &operation,
                    "issue-credentials",
                    "issue-1",
                    json!({"grant": delivery_grant()}),
                )
                .await;
            let delivery = f.deployments().ops.delivery(&id).unwrap().unwrap();
            if case == "record-before-control" {
                assert_eq!(status, StatusCode::OK, "{case}: {body}");
                let token = body["token"].as_str().unwrap();
                let first = &delivery.revoked[0];
                assert_eq!(id_of(token), first);
                assert_eq!(body["delivery"]["generation"], 1, "{body}");
                assert_eq!(body["delivery"]["credential_id"], first.as_str());
                let observed = &body["operation"]["observed"];
                assert_eq!(observed["credential_delivery"]["generation"], 1, "{body}");
                assert_eq!(observed["cancellation_requested"], false, "{body}");
                assert_eq!(delivery.generation, 2);
                let (status, ack) = f
                    .action(
                        &operation,
                        "acknowledge-delivery",
                        "ack-1",
                        json!({"delivery_generation": 1, "credential_id": first}),
                    )
                    .await;
                assert_eq!(status, StatusCode::CONFLICT, "{ack}");
                assert_eq!(ack["error"]["code"], "delivery_stale");
                continue;
            }
            assert_eq!(status, StatusCode::CONFLICT, "{case}: {body}");
            assert_eq!(body["error"]["code"], "candidate_superseded", "{case}");
            assert!(body.get("token").is_none(), "{case}: {body}");
            // The delivery record never changed; only the view revoked it.
            assert_eq!(delivery.generation, 1, "{case}");
            assert!(!delivery.acknowledged, "{case}");
            assert_eq!(
                f.snapshot().live_credential(&delivery.credential_id, now()),
                None,
                "{case}"
            );
        }
    }

    /// The same for a replacement overtaken by another replacement: its
    /// token is dropped, the acknowledgement of its ID is refused, and only
    /// the winner's exact generation and ID can be acknowledged.
    #[tokio::test]
    async fn a_replacement_overtaken_by_another_returns_no_token() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let (status, issued) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let first = issued["delivery"]["credential_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let intent = intent_of(&f, &id);
        let deployments = f.deployments();
        after_publication(&f, move || {
            let (ops, objects) = (&deployments.ops, &deployments.objects);
            super::super::replace_published_candidate(
                ops,
                objects,
                &intent,
                2,
                &direct_grant(),
                now(),
            )
            .unwrap();
        });
        let replace = json!({
            "delivery_generation": 1, "credential_id": first,
            "ack_irreversible": true, "grant": delivery_grant(),
        });
        let (status, body) = f
            .action(&operation, "replace-credentials", "replace-1", replace)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "candidate_superseded");
        assert!(body.get("token").is_none());
        let delivery = f.deployments().ops.delivery(&id).unwrap().unwrap();
        assert_eq!(delivery.generation, 3);
        let second = delivery.revoked[1].clone();
        let snapshot = f.snapshot();
        assert_eq!(snapshot.live_credential(&first, now()), None);
        assert_eq!(snapshot.live_credential(&second, now()), None);
        let (status, body) = f
            .action(
                &operation,
                "acknowledge-delivery",
                "ack-overtaken",
                json!({"delivery_generation": 2, "credential_id": second}),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "delivery_stale");
        let (status, body) = f
            .action(
                &operation,
                "acknowledge-delivery",
                "ack-winner",
                json!({"delivery_generation": 3, "credential_id": delivery.credential_id}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["delivery"]["credential_id"],
            json!(delivery.credential_id)
        );
        assert_eq!(body["delivery"]["generation"], 3);
    }

    /// A concurrent acknowledgement of the same candidate does not supersede
    /// it: the token is returned beside exactly its own ID and generation.
    #[tokio::test]
    async fn a_token_is_returned_only_beside_its_own_candidate() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let deployments = f.deployments();
        let op = id.clone();
        after_publication(&f, move || {
            let delivery = deployments.ops.delivery(&op).unwrap().unwrap();
            deployments
                .ops
                .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                .unwrap();
        });
        let (status, body) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = body["token"].as_str().unwrap();
        assert_eq!(
            body["delivery"],
            json!({"generation": 1, "credential_id": id_of(token), "acknowledged": true, "revoked": []})
        );
        assert_eq!(
            body["operation"]["observed"]["credential_delivery"],
            json!({"generation": 1, "credential_id": id_of(token), "acknowledged": true})
        );
        assert!(f.snapshot().authenticate(token, now()).is_ok());
    }

    /// Every stored object and its bytes: a refusal must leave them as is.
    fn stored(f: &Fixture) -> Vec<(String, Vec<u8>)> {
        let mut names = f.memory.names();
        names.sort();
        names
            .into_iter()
            .map(|name| {
                let bytes = f.memory.raw(&name).unwrap();
                (name, bytes)
            })
            .collect()
    }

    async fn mint_refused(f: &Fixture, operation: &Value, key: &str) {
        for (verb, extra) in [
            ("issue-credentials", json!({"grant": delivery_grant()})),
            (
                "replace-credentials",
                json!({
                    "delivery_generation": 1, "credential_id": "aaaaaaaaaaaa",
                    "grant": delivery_grant(), "ack_irreversible": true,
                }),
            ),
        ] {
            let (status, body) = f.action(operation, verb, key, extra).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{verb}: {body}");
            assert_eq!(body["error"]["code"], "insecure_transport", "{verb}");
            assert!(body.get("token").is_none());
        }
    }

    /// Review finding 1: `no-store` is not HTTPS. Over plain HTTP (a
    /// loopback-only listener included) issue and replace are refused
    /// before anything is minted, recorded or published, and a client's
    /// own `X-Forwarded-Proto` is not trusted without a configured proxy.
    #[tokio::test]
    async fn minting_over_plain_http_is_refused_before_anything_is_persisted() {
        let mut f = fixture_over(true, Some(TOKEN), false, false);
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let before = stored(&f);
        mint_refused(&f, &operation, "issue-plain").await;
        f.headers = vec![("x-forwarded-proto", "https")];
        mint_refused(&f, &operation, "issue-forged").await;
        assert_eq!(stored(&f), before, "a refusal persists nothing");
        assert!(f.deployments().ops.delivery(&id).unwrap().is_none());
        // Non-minting actions are unaffected.
        let (status, body) = f
            .action(&operation, "resume", "issue-plain", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// Review finding 1: behind `VLITE_TRUSTED_PROXY=1` only the proxy's
    /// own (last) `X-Forwarded-Proto: https` proves HTTPS.
    #[tokio::test]
    async fn minting_behind_a_trusted_proxy_needs_its_https_forwarding() {
        let mut f = fixture_over(true, Some(TOKEN), false, true);
        let operation = f.seeded("onboard-contoso").await;
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let before = stored(&f);
        for (key, headers) in [
            ("issue-none", vec![]),
            ("issue-http", vec![("x-forwarded-proto", "http")]),
            // A client-sent value the proxy appended `http` to.
            ("issue-spoofed", vec![("x-forwarded-proto", "https, http")]),
        ] {
            f.headers = headers;
            mint_refused(&f, &operation, key).await;
        }
        assert_eq!(stored(&f), before);
        f.headers = vec![("x-forwarded-proto", "https")];
        let (status, body) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = body["token"].as_str().unwrap();
        assert_eq!(
            f.deployments()
                .ops
                .delivery(&id)
                .unwrap()
                .unwrap()
                .credential_id,
            id_of(token)
        );
    }

    /// Review finding 2: cancelling an issued create revokes its candidate
    /// in the cancellation's own CAS, so a lost release cannot leave it
    /// live and the completed release never does.
    #[tokio::test]
    async fn cancel_after_issue_leaves_no_live_candidate() {
        let f = fixture();
        let operation = f.seeded("onboard-contoso").await;
        let tenant = operation["tenant_id"].as_str().unwrap().to_owned();
        let (status, issued) = f
            .action(
                &operation,
                "issue-credentials",
                "issue-1",
                json!({"grant": delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let token = issued["token"].as_str().unwrap().to_owned();
        let credential = id_of(&token).to_owned();
        assert!(f.snapshot().authenticate(&token, now()).is_ok());
        // The cancellation request lands; the release after the seal fails.
        f.memory.fault(Op::Put, CONTROL, Fault::Refuse, 1, 1);
        let (status, body) = f
            .action(&issued["operation"], "cancel", "cancel-1", json!({}))
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        let snapshot = f.snapshot();
        assert!(matches!(
            snapshot.lifecycle(&tenant).map(|entry| &entry.slot),
            Some(Slot::Reserved {
                cancellation_requested: true,
                ..
            })
        ));
        assert_eq!(snapshot.live_credential(&credential, now()), None);
        assert!(snapshot.authenticate(&token, now()).is_err());
        let (status, body) = f
            .action(&issued["operation"], "cancel", "cancel-1", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["observed"]["reserved"], false);
        let snapshot = f.snapshot();
        assert!(matches!(
            snapshot.lifecycle(&tenant).map(|entry| &entry.slot),
            Some(Slot::Released { .. })
        ));
        assert_eq!(snapshot.live_credential(&credential, now()), None);
        assert!(snapshot.authenticate(&token, now()).is_err());
    }

    /// DD-002: the command line never prints a credential; it may only
    /// acknowledge. Nothing is persisted by the refusal.
    #[test]
    fn cli_never_mints_a_candidate_credential() {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        let deployments = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let submit = Command::Submit {
            kind: Kind::Create,
            tenant: None,
            request: create_request("cli-key", "contoso")
                .to_string()
                .into_bytes(),
        };
        let created = run(&deployments, &store, None, submit, NOW).unwrap();
        let id = created["operation"]["operation_id"]
            .as_str()
            .unwrap()
            .to_owned();
        deployments.ops.claim(&id, "worker-a", None).unwrap();
        let seed = Seed {
            lineage: LINEAGE,
            digest: sha256_hex(b"seed"),
        };
        deployments
            .ops
            .record_seed(&id, &deployments.ops.fence_now(&id, "worker-a"), &seed)
            .unwrap();
        let operation = status(&deployments, &id).unwrap();
        let before = memory.names();
        for verb in ["issue-credentials", "replace-credentials"] {
            let request = json!({
                "idempotency_key": verb,
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
                "delivery_generation": 1,
                "credential_id": "abc",
                "ack_irreversible": true,
                "grant": {
                    "name": "contoso-initial",
                    "operations": ["read"],
                    "expires_unix_ms": NOW + DAY,
                },
            });
            let mut request = request;
            if verb == "issue-credentials" {
                let fields = request.as_object_mut().unwrap();
                fields.remove("delivery_generation");
                fields.remove("credential_id");
                fields.remove("ack_irreversible");
            }
            let command = Command::Act {
                operation: id.clone(),
                verb: verb.into(),
                request: request.to_string().into_bytes(),
            };
            let error = run(&deployments, &store, None, command, NOW).unwrap_err();
            assert_eq!(error.code, "transition_unavailable", "{verb}");
        }
        assert_eq!(memory.names(), before, "nothing was persisted");
        assert!(deployments.ops.delivery(&id).unwrap().is_none());
    }

    #[tokio::test]
    async fn intents_for_other_kinds_respect_routing_and_the_path() {
        let f = fixture();
        let readers = json!({
            "idempotency_key": "readers-1",
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {"state": "absent"}},
        });
        let path = format!("/v1/admin/tenant-deployments/{ROUTED}/readers");
        let (status, body) = f.call("POST", &path, Some(readers.clone())).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["operation"]["kind"], "set_readers");
        assert_eq!(body["operation"]["observed"]["routed"], true);
        // The path and the request must name the same tenant and kind.
        let wrong = format!("/v1/admin/tenant-deployments/{}/readers", "0".repeat(32));
        let (status, body) = f.call("POST", &wrong, Some(readers)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["error"]["code"], "operation_request_invalid");
        let retire = json!({
            "idempotency_key": "retire-1",
            "request": {"kind": "retire", "tenant_id": ROUTED, "expected_receipt": "a".repeat(64),
                "reason": "test", "data_disposition": "retain"},
        });
        let path = format!("/v1/admin/tenant-deployments/{ROUTED}/readers");
        let (status, _) = f.call("POST", &path, Some(retire)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// DD-009 decision 23(a): no HTTPS route accepts a transfer (the HTTPS
    /// accept route, A3, is deferred; only `tenant-deployment transfer`
    /// accepts one). Every submit route refuses a valid transfer request as
    /// not its own kind, before anything is persisted.
    #[tokio::test]
    async fn dd009_no_https_route_accepts_a_transfer() {
        let f = fixture();
        let request = json!({
            "idempotency_key": "transfer-1",
            "request": {"kind": "transfer", "tenant_id": ROUTED,
                "target": {"target_id": "dedicated",
                    "app_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer",
                    "environment_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env",
                    "installation_id": "installation", "scope_id": "scope",
                    "lineage": "0123456789abcdef", "authority_store_id": "store",
                    "authority_prefix": "authority/", "route_receipt_digest": "a".repeat(64),
                    "lifecycle_generation": "2"},
                "acknowledgement": {"report_id": "b".repeat(64), "expected_epoch": "1",
                    "expected_revision": "c".repeat(32)}},
        });
        let payload: Payload = serde_json::from_value(request["request"].clone()).unwrap();
        payload.validate().unwrap();
        let before = f.memory.names();
        for path in [
            "/v1/admin/tenant-deployments".to_owned(),
            format!("/v1/admin/tenant-deployments/{ROUTED}/readers"),
            format!("/v1/admin/tenant-deployments/{ROUTED}/migrations"),
            format!("/v1/admin/tenant-deployments/{ROUTED}/retire"),
        ] {
            let (status, body) = f.call("POST", &path, Some(request.clone())).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {body}");
            assert_eq!(body["error"]["code"], "operation_request_invalid", "{path}");
        }
        assert_eq!(f.memory.names(), before, "nothing was persisted");
    }

    /// ITEM-008: the legacy reader-pin path rewrites whole set records;
    /// isolated pins and an offline scoped-grant template exist, but
    /// production scope and mount enforcement remain unproven. R1: a reader
    /// submission takes no slot (only its plan-anchored actuator reserves);
    /// EPIC-005: cancelling it withdraws it without a slot, so later
    /// lifecycle anchoring is never poisoned.
    #[tokio::test]
    async fn reader_fleets_are_denied_until_pin_scope_is_proven() {
        let f = fixture();
        let path = format!("/v1/admin/tenant-deployments/{ROUTED}/readers");
        let present = json!({
            "idempotency_key": "readers-present",
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {
                "state": "present", "min_replicas": 1, "max_replicas": 2,
                "reader_profile": sha(PROFILE), "scaling_rule": sha(INIT),
                "read_routing": "writer_only"}},
            "contents": [PROFILE, INIT],
        });
        let before = f.snapshot().lifecycle(ROUTED).cloned();
        let (status, body) = f.call("POST", &path, Some(present.clone())).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let operation = body["operation"].clone();
        assert_eq!(operation["phase"], "accepted");
        assert_eq!(operation["observed"]["reserved"], false);
        let (_, again) = f.call("POST", &path, Some(present)).await;
        assert_eq!(
            again["operation"]["operation_id"],
            operation["operation_id"]
        );
        assert_eq!(f.snapshot().lifecycle(ROUTED).cloned(), before, "no slot");
        assert!(
            operation["next_step"]
                .as_str()
                .unwrap()
                .contains("pin scope"),
            "{operation}"
        );
        let (status, body) = f.action(&operation, "resume", "resume-1", json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "pin_scope_unproven");
        // Refused before any record: the key stays free for cancel, which
        // withdraws the unreserved submission and leaves the slot alone.
        let (status, body) = f.action(&operation, "cancel", "resume-1", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["phase"], "cancelled");
        assert_eq!(f.snapshot().lifecycle(ROUTED).cloned(), before, "no anchor");
        let absent = json!({
            "idempotency_key": "readers-absent",
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {"state": "absent"}},
        });
        let (status, body) = f.call("POST", &path, Some(absent)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let (status, body) = f
            .action(&body["operation"], "resume", "resume-2", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn surface_needs_configuration_and_administrator_authentication() {
        let unconfigured = fixture_with(false, Some(TOKEN));
        let (status, body) = unconfigured
            .call(
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("k", "contoso")),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "tenant_deployments_not_configured");
        let open = fixture_with(true, None);
        let (status, body) = open
            .call_as(
                None,
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("k", "contoso")),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], "admin_auth_required");
        let f = fixture();
        let (status, _) = f
            .call_as(
                None,
                "POST",
                "/v1/admin/tenant-deployments",
                Some(create_request("k", "contoso")),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    /// Capabilities advertise `features.tenant_deployments` exactly when the
    /// managed routes are configured, so the dashboard need not probe for 404.
    #[test]
    fn capabilities_advertise_whether_tenant_deployments_are_configured() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for (configured, token) in [
            (true, Some(TOKEN)),
            (false, Some(TOKEN)),
            (true, None),
            (false, None),
        ] {
            let f = fixture_with(configured, token);
            let (status, body) =
                runtime.block_on(f.call_as(token, "GET", "/v1/capabilities", None));
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(
                body["features"]["tenant_deployments"],
                json!(configured),
                "configured={configured} token={token:?}: {body}"
            );
        }
        // The flag follows the managed runtime wiring too.
        let directory = tempfile::tempdir().unwrap();
        let (config, _) = runtime_files(directory.path());
        let opened = TenantDeploymentsConfig::read(&config)
            .unwrap()
            .open(&directory.path().join("admin"))
            .unwrap();
        let mut served = fixture_with(false, Some(TOKEN));
        served.app = crate::server::configured_routes(
            served
                .service
                .clone()
                .with_managed_tenant_deployments(&opened),
        );
        let (status, body) = runtime.block_on(served.call("GET", "/v1/capabilities", None));
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["features"]["tenant_deployments"], true, "{body}");
        drop(served);
        drop(runtime);
    }

    const LIST: &str = "/v1/admin/tenant-deployment-operations";

    /// ITEM-023 (TEST-015): the list is refused exactly like its sibling
    /// status route, and a read-only token is not an administrator.
    #[tokio::test]
    async fn operation_list_needs_configuration_and_administrator_authentication() {
        let unconfigured = fixture_with(false, Some(TOKEN));
        let (status, body) = unconfigured.call("GET", LIST, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "tenant_deployments_not_configured");
        let open = fixture_with(true, None);
        let (status, body) = open.call_as(None, "GET", LIST, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["error"]["code"], "admin_auth_required");
        let f = fixture();
        let (status, _) = f.call_as(None, "GET", LIST, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let reader = "tenant_deployment_reader_0123456789_ABCDEFGHIJ";
        f.service.admin.auth.lock().unwrap().read_only = Some(BearerToken::new(reader).unwrap());
        let sibling = format!("{LIST}/{}", "0".repeat(32));
        for path in [LIST, sibling.as_str()] {
            let (status, body) = f.call_as(Some(reader), "GET", path, None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            assert_eq!(body["error"]["code"], "read_only", "{path}");
        }
    }

    /// ITEM-023 (TEST-015): pages of exactly the sibling's redacted status,
    /// ascending by operation ID after an exclusive cursor.
    #[tokio::test]
    async fn operation_list_pages_the_redacted_status_by_operation_id() {
        let f = fixture();
        let (status, body) = f.call("GET", LIST, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body, json!({"operations": [], "next_after": null}));
        let reserved = f.create("list-reserved-secret-key").await;
        let cancelled = f.create("list-cancelled-secret-key").await;
        let (status, body) = f
            .action(&cancelled, "cancel", "list-cancel-secret-key", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let readers = json!({
            "idempotency_key": "list-readers-secret-key",
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {"state": "absent"}},
        });
        let path = format!("/v1/admin/tenant-deployments/{ROUTED}/readers");
        let (status, accepted) = f.call("POST", &path, Some(readers)).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let mut ids: Vec<String> = [&reserved, &cancelled, &accepted["operation"]]
            .iter()
            .map(|operation| operation["operation_id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        let mut statuses = Vec::new();
        for id in &ids {
            let (status, body) = f.call("GET", &format!("{LIST}/{id}"), None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            statuses.push(body["operation"].clone());
        }
        let mut phases: Vec<&str> = statuses
            .iter()
            .map(|operation| operation["phase"].as_str().unwrap())
            .collect();
        phases.sort();
        assert_eq!(phases, ["accepted", "cancelled", "reserved"]);
        for (query, expected) in [
            (
                String::new(),
                json!({"operations": statuses, "next_after": null}),
            ),
            (
                "?limit=3".to_owned(),
                json!({"operations": statuses, "next_after": null}),
            ),
            (
                format!("?after={}&limit=2", ids[1]),
                json!({"operations": statuses[2..], "next_after": null}),
            ),
            (
                format!("?after={}", "0".repeat(32)),
                json!({"operations": statuses, "next_after": null}),
            ),
            (
                format!("?after={}", ids[2]),
                json!({"operations": [], "next_after": null}),
            ),
            (
                format!("?after={}", "f".repeat(32)),
                json!({"operations": [], "next_after": null}),
            ),
        ] {
            let (status, body) = f.call("GET", &format!("{LIST}{query}"), None).await;
            assert_eq!(status, StatusCode::OK, "{query}: {body}");
            assert_eq!(body, expected, "{query}");
        }
        let (status, first) = f.call("GET", &format!("{LIST}?limit=2"), None).await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["operations"], json!(statuses[..2]));
        let cursor = first["next_after"].as_str().unwrap();
        assert!(!ids.iter().any(|id| id == cursor));
        let (status, second) = f
            .call("GET", &format!("{LIST}?after={cursor}&limit=2"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(
            second,
            json!({"operations": statuses[2..], "next_after": null})
        );
        let (status, first) = f
            .call("GET", &format!("{LIST}?limit=1&after={}", ids[0]), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{first}");
        assert_eq!(first["operations"], json!(statuses[1..2]));
        let cursor = first["next_after"].as_str().unwrap();
        let (status, second) = f.call("GET", &format!("{LIST}?after={cursor}"), None).await;
        assert_eq!(status, StatusCode::OK, "{second}");
        assert_eq!(
            second,
            json!({"operations": statuses[2..], "next_after": null})
        );
        let (_, body) = f.call("GET", LIST, None).await;
        let text = body.to_string();
        for secret in [
            "list-reserved-secret-key",
            "list-cancelled-secret-key",
            "list-cancel-secret-key",
            "list-readers-secret-key",
            &sha("list-reserved-secret-key"),
            SECRET,
            PROFILE,
            TOKEN,
            "idempotency",
        ] {
            assert!(!text.contains(secret), "the list leaks {secret}: {text}");
        }
    }

    /// ITEM-023: a malformed, out-of-range, repeated or unknown query
    /// parameter is refused like kv's and logs' list queries.
    #[tokio::test]
    async fn operation_list_refuses_invalid_queries() {
        let f = fixture();
        let afters = [
            "a".repeat(31),
            "a".repeat(33),
            "A".repeat(32),
            "g".repeat(32),
        ];
        for query in [
            "limit=0",
            "limit=101",
            "limit=-1",
            "limit=%2B1",
            "limit=+1",
            "limit=%201",
            "limit=1.0",
            "limit=abc",
            "limit=",
            "limit=01",
            "limit=1&limit=2",
            "after=",
            "after=not-an-operation-id",
            "cursor=x",
            "limit=1&tenant=x",
        ]
        .map(str::to_owned)
        .into_iter()
        .chain(afters.map(|after| format!("after={after}")))
        {
            let (status, body) = f.call("GET", &format!("{LIST}?{query}"), None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
            assert_eq!(body["error"]["code"], "invalid_query", "{query}");
        }
        for query in ["limit=1", "limit=100"] {
            let (status, body) = f.call("GET", &format!("{LIST}?{query}"), None).await;
            assert_eq!(status, StatusCode::OK, "{query}: {body}");
        }
    }

    /// ITEM-023: an operation is listed iff its intent exists, as status
    /// decides, and other names under the prefix are ignored. A page reads
    /// only its own records; one it cannot read fails it as status fails.
    #[tokio::test]
    async fn operation_list_reads_only_its_page_and_ignores_stray_names() {
        let f = fixture();
        let mut ids = Vec::new();
        for key in ["list-a", "list-b", "list-c"] {
            let operation = f.create(key).await;
            ids.push(operation["operation_id"].as_str().unwrap().to_owned());
        }
        ids.sort();
        let (status, all) = f.call("GET", LIST, None).await;
        assert_eq!(status, StatusCode::OK, "{all}");
        for stray in [
            format!("{PREFIX}/stray.json"),
            format!("{PREFIX}/contents/{}", sha("stray")),
            format!("{PREFIX}/operations/not-an-operation/intent.json"),
            format!("{PREFIX}/operations/{}/intent.json", "A".repeat(32)),
            format!("{PREFIX}/operations/{}/journal.json", "b".repeat(32)),
            format!("{PREFIX}/operations/{}/actions/{}.json", ids[0], sha("x")),
        ] {
            f.memory.set_raw(&stray, b"{}");
        }
        assert_eq!(
            f.call("GET", LIST, None).await,
            (StatusCode::OK, all.clone())
        );
        let operations = all["operations"].as_array().unwrap();
        // The third record is unreadable: only a page holding it fails.
        f.memory.fault(
            Op::Get,
            &format!("{}/", ids[2]),
            Fault::Refuse,
            0,
            usize::MAX,
        );
        let (status, body) = f.call("GET", &format!("{LIST}?limit=2"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let cursor = body["next_after"].as_str().unwrap();
        assert!(cursor.starts_with("v1."));
        assert_ne!(cursor, ids[1]);
        assert_eq!(
            body,
            json!({"operations": operations[..2], "next_after": cursor})
        );
        let single = f.call("GET", &format!("{LIST}/{}", ids[2]), None).await;
        assert_eq!(single.0, StatusCode::SERVICE_UNAVAILABLE, "{}", single.1);
        let after = format!("{LIST}?after={cursor}");
        assert_eq!(f.call("GET", &after, None).await, single);
        let legacy_after = format!("{LIST}?after={}", ids[1]);
        assert_eq!(f.call("GET", &legacy_after, None).await, single);
        // A corrupt intent fails its page with status's error too.
        f.memory.set_raw(
            &format!("{PREFIX}/operations/{}/intent.json", ids[0]),
            b"not json",
        );
        let single = f.call("GET", &format!("{LIST}/{}", ids[0]), None).await;
        assert_eq!(single.1["error"]["code"], "operation_state_invalid");
        let first = format!("{LIST}?limit=1");
        assert_eq!(f.call("GET", &first, None).await, single);
    }

    #[tokio::test]
    async fn legacy_create_is_unchanged() {
        let f = fixture();
        let (status, body) = f
            .call("POST", "/v1/admin/tenants", Some(json!({"name": "legacy"})))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["tenant"]["id"].as_str().unwrap();
        assert!(
            f.snapshot().lifecycle(id).is_none(),
            "legacy create reserves nothing"
        );
        assert!(
            f.memory
                .names()
                .iter()
                .all(|name| !name.starts_with(PREFIX)),
            "legacy create records no operation"
        );
    }

    #[test]
    fn create_with_id_is_idempotent_and_refuses_a_different_tenant() {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let first = store
            .create_with_id(None, ROUTED, "a", Some(5), "op")
            .unwrap();
        let again = store
            .create_with_id(None, ROUTED, "a", Some(5), "op")
            .unwrap();
        assert_eq!((first.id.as_str(), again.name.as_str()), (ROUTED, "a"));
        assert_eq!(store.snapshot().unwrap().len(), 1);
        for (name, max) in [("b", Some(5)), ("a", None)] {
            let Err(error) = store.create_with_id(None, ROUTED, name, max, "op") else {
                panic!("a different tenant under the same ID was accepted");
            };
            assert_eq!(error.code, "tenant_id_conflict");
        }
        assert!(
            store
                .create_with_id(None, &"0".repeat(32), "", None, "op")
                .is_err()
        );
    }

    #[test]
    fn cli_core_submits_reads_and_acts_with_the_same_contracts() {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        let deployments = Deployments::new(memory, CONTROL, PREFIX);
        let log = audit::Log::open(directory.path()).unwrap();
        let submit = Command::Submit {
            kind: Kind::Create,
            tenant: None,
            request: create_request("cli-key", "contoso")
                .to_string()
                .into_bytes(),
        };
        let created = run(&deployments, &store, Some(&log), submit, NOW).unwrap();
        let operation = created["operation"].clone();
        assert_eq!(operation["phase"], "reserved");
        let id = operation["operation_id"].as_str().unwrap().to_owned();
        let status = run(
            &deployments,
            &store,
            None,
            Command::Status {
                operation: id.clone(),
            },
            NOW,
        )
        .unwrap();
        assert_eq!(status["operation"], operation);
        let action = |verb: &str, key: &str| Command::Act {
            operation: id.clone(),
            verb: verb.into(),
            request: json!({
                "idempotency_key": key,
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
            })
            .to_string()
            .into_bytes(),
        };
        let error = run(&deployments, &store, None, action("release", "r"), NOW).unwrap_err();
        assert_eq!(error.code, "irreversible_ack_required");
        let cancelled = run(&deployments, &store, Some(&log), action("cancel", "c"), NOW).unwrap();
        assert_eq!(cancelled["operation"]["phase"], "cancelled");
        let error = run(
            &deployments,
            &store,
            None,
            Command::Act {
                operation: id,
                verb: "cancel".into(),
                request: b"{\"idempotency_key\":\"c\",\"token\":\"x\"}".to_vec(),
            },
            NOW,
        )
        .unwrap_err();
        assert_eq!(error.code, "operation_request_invalid");
    }

    /// The HA writer-secret consumer: `archive-target --deployment` resolves
    /// the create linked to that deployment at acceptance, writes no audit
    /// entry, refuses an unlinked, malformed or rebound deployment and never
    /// takes a caller-supplied operation.
    #[test]
    fn cli_archive_target_resolves_the_store_linked_deployment() {
        use super::super::archive_target::tests::{DEPLOYMENT, linked, target};
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        let deployments = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let log = audit::Log::open(directory.path()).unwrap();
        let submit = |key: &str, name: &str, target: Option<_>| {
            let mut request = create_request(key, name);
            if let Some(target) = target {
                request["request"]["archive_target"] = serde_json::to_value(target).unwrap();
            }
            let command = Command::Submit {
                kind: Kind::Create,
                tenant: None,
                request: request.to_string().into_bytes(),
            };
            run(&deployments, &store, Some(&log), command, NOW).map(|created| {
                created["operation"]["operation_id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
        };
        let bound = submit("bound-key", "contoso", Some(linked(1))).unwrap();
        submit("legacy-key", "fabrikam", None).unwrap();
        submit("unlinked-key", "northwind", Some(target(1))).unwrap();
        // Another tenant's create naming the same deployment is refused.
        let error = submit("replay-key", "tailspin", Some(linked(1))).unwrap_err();
        assert_eq!(error.code, "deployment_link_conflict");
        let read = |deployments: &Deployments, deployment: &str| {
            run(
                deployments,
                &store,
                None,
                Command::ArchiveTarget {
                    deployment: deployment.into(),
                },
                NOW,
            )
        };
        let audited = std::fs::read(directory.path().join("audit.log")).ok();
        // A restarted control plane over the same store re-reads it.
        let restarted = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let view = read(&restarted, DEPLOYMENT).unwrap();
        let target = &view["archive_target"];
        assert_eq!(target["deployment_id"], DEPLOYMENT);
        assert_eq!(target["operation_id"], bound.as_str());
        assert_eq!(target["generation"], 1);
        assert_eq!(target["account"], "contosoarchive");
        // The control projection is the same record's, never caller-supplied.
        assert_eq!(
            target["control_projection"],
            json!({
                "account": "contosoarchive",
                "container": "control-projection",
                "coordination_container": "control-coordination",
                "prefix": "tenants/contoso/",
            })
        );
        assert!(is_hex(target["tenant_id"].as_str().unwrap(), 32));
        assert_eq!(read(&deployments, DEPLOYMENT).unwrap(), view);
        assert_eq!(
            std::fs::read(directory.path().join("audit.log")).ok(),
            audited
        );
        for unlinked in ["other-ha", "../x", "", bound.as_str()] {
            assert_eq!(
                read(&deployments, unlinked).unwrap_err().code,
                "deployment_link_unbound"
            );
        }
        // A link tampered to name another operation is never resolved.
        let link = format!("{PREFIX}/deployment-links/{DEPLOYMENT}.json");
        let mut value: Value = serde_json::from_slice(&memory.raw(&link).unwrap()).unwrap();
        value["operation_id"] = json!("0".repeat(32));
        memory.delete(&link).unwrap();
        memory
            .put(&link, &serde_json::to_vec(&value).unwrap(), Cond::Create)
            .unwrap();
        assert_eq!(
            read(&restarted, DEPLOYMENT).unwrap_err().code,
            "deployment_link_mismatch"
        );
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        for refused in [
            &["archive-target", "--request-file", "x"][..],
            &["archive-target", "--tenant", "t"],
            &["archive-target", "--aca-job", JOB],
            &["archive-target", "--operation", &bound],
            &["archive-target", "--deployment"],
            &["deliver-writer-key"],
            &["deliver-writer-key", "--deployment"],
            &["deliver-writer-key", "--operation", &bound],
            &["deliver-writer-key", "--tenant", "t"],
            &["deliver-writer-key", "--request-file", "x"],
            &["seed-writer"],
            &["seed-writer", "--deployment"],
            &["seed-writer", "--operation", &bound],
            &["seed-writer", "--tenant", "t"],
            &["seed-writer", "--deployment", DEPLOYMENT, "--aca-job", JOB],
            &[
                "deliver-writer-key",
                "--deployment",
                DEPLOYMENT,
                "--writer-app",
                "x",
            ],
            // No caller file names or overrides the projection.
            &[
                "archive-target",
                "--deployment",
                DEPLOYMENT,
                "--control-projection",
                "x",
            ],
        ] {
            let error = command_line(&args(refused)).unwrap_err();
            assert!(error.starts_with("invalid_arguments"), "{error}");
        }
    }

    /// The reader-approval producer: `approve-readers --request-file` stores
    /// the administrator's approval create-only against the store-linked
    /// deployment's create and generation, audits only a new record, replays
    /// an identical one, refuses a different one and anything unbound, and
    /// takes no operation, tenant or deployment flag.
    #[test]
    fn cli_approve_readers_binds_an_admin_approval_to_the_linked_deployment() {
        use super::super::archive_target::tests::{DEPLOYMENT, linked, reader_approval};
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        let deployments = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let log = audit::Log::open(directory.path()).unwrap();
        let mut request = create_request("bound-key", "contoso");
        request["request"]["archive_target"] = serde_json::to_value(linked(1)).unwrap();
        let command = Command::Submit {
            kind: Kind::Create,
            tenant: None,
            request: request.to_string().into_bytes(),
        };
        let created = run(&deployments, &store, Some(&log), command, NOW).unwrap();
        let bound = created["operation"]["operation_id"].as_str().unwrap();
        let tenant = created["operation"]["tenant_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let approval = |deployment: &str, generation: u64, edit: fn(&mut Value)| {
            let mut value = json!({
                "deployment_id": deployment,
                "generation": generation,
                "approval": serde_json::to_value(reader_approval(&tenant)).unwrap(),
            });
            edit(&mut value);
            value.to_string().into_bytes()
        };
        let approve = |deployments: &Deployments, request: Vec<u8>| {
            run(
                deployments,
                &store,
                Some(&log),
                Command::ApproveReaders { request },
                NOW,
            )
        };
        let events = || {
            std::fs::read_to_string(directory.path().join("audit.jsonl"))
                .unwrap()
                .matches("tenant_deployment_readers_approved")
                .count()
        };
        let view = approve(&deployments, approval(DEPLOYMENT, 1, |_| {})).unwrap();
        let view = &view["reader_approval"];
        assert_eq!(view["deployment_id"], DEPLOYMENT);
        assert_eq!(view["tenant_id"], tenant.as_str());
        assert_eq!(view["operation_id"], bound);
        assert_eq!(view["generation"], 1);
        assert_eq!(view["reader_profile"], "a".repeat(64));
        assert_eq!(view["duplicate"], false);
        assert_eq!(events(), 1);
        // A restarted control plane replays the identical approval without
        // a second audit entry, and refuses a different one.
        let restarted = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let again = approve(&restarted, approval(DEPLOYMENT, 1, |_| {})).unwrap();
        assert_eq!(again["reader_approval"]["duplicate"], true);
        assert_eq!(events(), 1);
        type Edit = fn(&mut Value);
        let cases: [(&str, &str, u64, Edit); 6] = [
            ("reader_approval_conflict", DEPLOYMENT, 1, |v| {
                v["approval"]["endpoint"] = json!("https://other.internal")
            }),
            ("deployment_link_unbound", "other-ha", 1, |_| {}),
            ("reader_approval_mismatch", DEPLOYMENT, 2, |_| {}),
            ("reader_approval_mismatch", DEPLOYMENT, 1, |v| {
                v["approval"]["tenant_id"] = json!("f".repeat(32))
            }),
            ("operation_request_invalid", DEPLOYMENT, 1, |v| {
                v["approval"]["reader_profile"] = json!("not-a-digest")
            }),
            ("operation_request_invalid", DEPLOYMENT, 1, |v| {
                v["operation_id"] = json!("0".repeat(32))
            }),
        ];
        for (code, deployment, generation, edit) in cases {
            let error = approve(&restarted, approval(deployment, generation, edit)).unwrap_err();
            assert_eq!(error.code, code);
        }
        assert_eq!(events(), 1);
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        for refused in [
            &["approve-readers"][..],
            &[
                "approve-readers",
                "--request-file",
                "x",
                "--operation",
                bound,
            ],
            &["approve-readers", "--request-file", "x", "--tenant", "t"],
            &[
                "approve-readers",
                "--request-file",
                "x",
                "--deployment",
                DEPLOYMENT,
            ],
            &["approve-readers", "--request-file", "x", "--aca-job", JOB],
        ] {
            let error = command_line(&args(refused)).unwrap_err();
            assert!(error.starts_with("invalid_arguments"), "{error}");
        }
        assert!(USAGE.contains("| approve-readers --request-file <file> |"));
    }

    /// DD-009 decision 41 P5: `d9-accept` parses its own flags (amendment 2
    /// of the section 1.8 addendum), never the generic parser's, so every
    /// refusal of it prints its refused line first.
    #[test]
    fn cli_routes_d9_accept_to_its_own_flags() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let error = command_line(&args(&["d9-accept"])).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments: --target-file is required; usage: "),
            "{error}"
        );
        let error = command_line(&args(&["d9-accept", "--operation", "x"])).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments: argument 1 is not an option of this command"),
            "{error}"
        );
        assert!(USAGE.contains("| d9-accept --tenant <id> --request <n> |"));
    }

    /// `app-names` computes, offline, the operation ID a create's key gets
    /// and the operation-bound names its profile must give its owned apps
    /// for the worker to create them, so a requester can write the profile
    /// before submitting. It reads no admin directory or store.
    #[test]
    fn cli_app_names_are_the_ones_the_create_binds() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let names = command_line(&args(&[
            "app-names",
            "--key",
            "contoso",
            "--labels",
            "writer,reader-1",
        ]))
        .unwrap();
        let id = Operations::operation_id(CLI_ACTOR, "contoso");
        assert_eq!(
            names,
            json!({
                "principal": CLI_ACTOR,
                "operation_id": id,
                "apps": {
                    "writer": aca::bound_app_name(&id, "writer").unwrap(),
                    "reader-1": aca::bound_app_name(&id, "reader-1").unwrap(),
                },
                "seed_key_reference": aca::seed_key_reference(&id).unwrap(),
            })
        );
        // A dashboard create is keyed by its signed-in administrator.
        let names = command_line(&args(&[
            "app-names",
            "--key",
            "contoso",
            "--labels",
            "writer",
            "--principal",
            "admin_token",
        ]))
        .unwrap();
        let id = Operations::operation_id("admin_token", "contoso");
        assert_eq!(names["operation_id"], json!(id));
        assert_eq!(
            names["apps"]["writer"],
            json!(aca::bound_app_name(&id, "writer").unwrap())
        );
        let long = "k".repeat(257);
        for refused in [
            &["app-names", "--labels", "writer"][..],
            &["app-names", "--key", "contoso"],
            &["app-names", "--key", "", "--labels", "writer"],
            &["app-names", "--key", &long, "--labels", "writer"],
            &["app-names", "--key", "contoso", "--labels", "Writer"],
            &["app-names", "--key", "contoso", "--labels", "writer,"],
            &["app-names", "--key", "contoso", "--labels", "writer,writer"],
            &[
                "app-names",
                "--key",
                "contoso",
                "--labels",
                "w",
                "--admin-dir",
                "x",
            ],
            &["app-names", "--key", "a\tb", "--labels", "writer"],
            &[
                "app-names",
                "--key",
                "k",
                "--labels",
                "w",
                "--principal",
                "",
            ],
        ] {
            let error = command_line(&args(refused)).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments"),
                "{refused:?}: {error}"
            );
        }
        assert!(
            USAGE.contains("| app-names --key <key> --labels <label,...> [--principal <actor>] | seed-install --operation <id> |")
        );
    }

    /// `seed-install` takes exactly one lowercase 32-hex `--operation` and
    /// no store or admin flag; a well-formed line reaches only the
    /// installer, which refuses here (no delivered bundle mount) by code.
    #[test]
    fn cli_seed_install_takes_only_its_operation() {
        let args = |line: &[&str]| line.iter().map(OsString::from).collect::<Vec<_>>();
        let operation = "0123456789abcdef0123456789abcdef";
        let upper = operation.to_ascii_uppercase();
        for refused in [
            &["seed-install"][..],
            &["seed-install", "--operation"],
            &["seed-install", "--operation", &operation[1..]],
            &["seed-install", "--operation", &upper],
            &["seed-install", "--operation", operation, "--admin-dir", "x"],
            &[
                "seed-install",
                "--operation",
                operation,
                "--operation",
                operation,
            ],
        ] {
            let error = command_line(&args(refused)).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments"),
                "{refused:?}: {error}"
            );
        }
        let error = command_line(&args(&["seed-install", "--operation", operation])).unwrap_err();
        assert!(
            [
                "seed_install_unavailable",
                "seed_install_bundle_invalid",
                "seed_key_unavailable"
            ]
            .iter()
            .any(|code| error.starts_with(code)),
            "{error}"
        );
    }

    /// `ready` names exactly one create, its bound writer app, the
    /// validator credential and the stores it reads; malformed input is
    /// refused before any admin directory or store is opened.
    #[test]
    fn cli_ready_parses_only_a_complete_bound_request() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target.json");
        std::fs::write(
            &target,
            json!({"account": "contosoctl", "container": "control", "prefix": "p/"}).to_string(),
        )
        .unwrap();
        let target = target.to_str().unwrap().to_owned();
        let operation = "0123456789abcdef0123456789abcdef";
        let app = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.App/containerApps/contoso-writer";
        let line = |changes: &[(&str, Option<&str>)]| {
            let mut flags = vec![
                ("--operation", operation),
                ("--writer-app", app),
                ("--validator", "abcdefgh2345"),
                ("--gateway-trust-file", "trust.json"),
                ("--authority-target-file", "authority.json"),
                ("--target-file", target.as_str()),
                ("--object", "control/state.json"),
                ("--admin-dir", "admin"),
            ];
            for (name, value) in changes {
                flags.retain(|(flag, _)| flag != name);
                if let Some(value) = value {
                    flags.push((name, value));
                }
            }
            let mut args = vec![OsString::from("ready")];
            for (flag, value) in flags {
                args.extend([OsString::from(flag), OsString::from(value)]);
            }
            args
        };
        let (command, _, _) = parse_command(&line(&[])).unwrap();
        assert!(matches!(
            command,
            Command::Ready { ref operation, ref validator, control: None, .. }
                if operation == "0123456789abcdef0123456789abcdef" && validator == "abcdefgh2345"
        ));
        let storage = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.Storage/storageAccounts/contosoarchive";
        for (refused, changes) in [
            ("operation", &[("--operation", None)][..]),
            ("short operation", &[("--operation", Some("0123"))]),
            (
                "upper operation",
                &[("--operation", Some("0123456789ABCDEF0123456789ABCDEF"))],
            ),
            ("writer", &[("--writer-app", None)]),
            ("writer type", &[("--writer-app", Some(storage))]),
            ("writer text", &[("--writer-app", Some("w"))]),
            ("validator", &[("--validator", None)]),
            ("validator length", &[("--validator", Some("abcdefgh234"))]),
            (
                "validator alphabet",
                &[("--validator", Some("abcdefgh2341"))],
            ),
            ("trust", &[("--gateway-trust-file", None)]),
            ("authority", &[("--authority-target-file", None)]),
            ("foreign flag", &[("--deployment", Some("d"))]),
        ] {
            let error = parse_command(&line(changes)).err().unwrap();
            assert!(error.starts_with("invalid_arguments"), "{refused}: {error}");
        }
        assert!(USAGE.contains(
            "| ready --operation <id> --writer-app <container app resource id> \
             --gateway-trust-file <file> --validator <credential id> \
             --authority-target-file <file> [--authority-shared-key-file <file>] \
             [--validator-signer-file <file>] |"
        ));
    }

    #[test]
    fn cli_refuses_literal_arguments_and_unknown_verbs() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        let error = command_line(&args(&["explode"])).unwrap_err();
        assert!(error.starts_with("invalid_arguments"), "{error}");
        let error = command_line(&args(&[
            "cancel",
            "--operation",
            "0",
            "--idempotency-key",
            "literal-secret",
        ]))
        .unwrap_err();
        assert!(error.starts_with("invalid_arguments"), "{error}");
        assert!(!error.contains("literal-secret"));
        let error = command_line(&args(&["status", "--request-file", "x"])).unwrap_err();
        assert!(error.starts_with("invalid_arguments"), "{error}");
    }

    const JOB: &str =
        "/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/jobs/test-worker";

    /// OD-002: a malformed `--aca-job` is refused before the target file,
    /// the admin directory or the store is touched.
    #[test]
    fn cli_work_refuses_a_malformed_aca_job_before_anything() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        for job in [
            "test-worker",
            "/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/jobs/Test-Worker",
            "/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/jobs/test-worker/executions/test-worker-abc12",
        ] {
            let error = command_line(&args(&[
                "work",
                "--aca-job",
                job,
                "--target-file",
                "missing-target.json",
                "--object",
                "control/state.json",
                "--admin-dir",
                "missing-admin",
            ]))
            .unwrap_err();
            assert!(error.starts_with("invalid_arguments: --aca-job"), "{error}");
        }
    }

    /// ITEM-022: `work` takes only an optional `--operation` beside the
    /// store flags, and holds the admin directory like every verb.
    #[test]
    fn cli_work_takes_an_optional_operation_under_the_admin_lock() {
        let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
        for refused in [
            &["work", "--request-file", "x"][..],
            &["work", "--tenant", "t"],
            &["work", "--operation"],
            &["work", "--aca-job"],
            &["work"],
            &["status", "--aca-job", JOB],
        ] {
            let error = command_line(&args(refused)).unwrap_err();
            assert!(error.starts_with("invalid_arguments"), "{error}");
        }
        assert!(USAGE.contains("| work [--operation <id>] [--aca-job <job resource id>] |"));
        let directory = tempfile::tempdir().unwrap();
        let (config, value) = runtime_files(directory.path());
        let admin = directory.path().join("admin");
        let opened = TenantDeploymentsConfig::read(&config)
            .unwrap()
            .open(&admin)
            .unwrap();
        let mut work = vec![
            "work",
            "--operation",
            "0",
            "--target-file",
            value["target_file"].as_str().unwrap(),
            "--object",
            "control/state.json",
            "--admin-dir",
            admin.to_str().unwrap(),
        ];
        let error = command_line(&args(&work)).unwrap_err();
        assert!(error.starts_with("admin_dir_busy"), "{error}");
        drop(opened);
        // Refused before any store request: the target's port is closed.
        work.extend([
            "--shared-key-file",
            value["shared_key_file"].as_str().unwrap(),
        ]);
        let error = command_line(&args(&work)).unwrap_err();
        assert!(error.starts_with("operation_not_found"), "{error}");
        // A well-formed `--aca-job` changes nothing else.
        work.extend(["--aca-job", JOB]);
        let error = command_line(&args(&work)).unwrap_err();
        assert!(error.starts_with("operation_not_found"), "{error}");
    }

    /// A `--tenant-deployments-file` naming a loopback emulator target
    /// whose port is closed: nothing below contacts it.
    fn runtime_files(root: &std::path::Path) -> (std::path::PathBuf, Value) {
        let target = root.join("target.json");
        std::fs::write(
            &target,
            json!({"account":"devstoreaccount1","container":"data","coordination_container":"coord",
                "prefix":"p/","endpoint":"http://127.0.0.1:9/devstoreaccount1",
                "auth":"emulator_shared_key"})
            .to_string(),
        )
        .unwrap();
        let key = root.join("key");
        std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
        let config = root.join("tenant-deployments.json");
        let value = json!({"target_file": target, "object": "control/state.json",
            "shared_key_file": key});
        std::fs::write(&config, value.to_string()).unwrap();
        (config, value)
    }

    #[test]
    fn runtime_configuration_is_bounded_strict_and_validated() {
        let directory = tempfile::tempdir().unwrap();
        let (config, base) = runtime_files(directory.path());
        assert!(
            !TenantDeploymentsConfig::read(&config)
                .unwrap()
                .auto_seed_installer
        );
        let mut enabled = base.clone();
        enabled["auto_seed_installer"] = json!(true);
        std::fs::write(&config, enabled.to_string()).unwrap();
        assert!(
            TenantDeploymentsConfig::read(&config)
                .unwrap()
                .auto_seed_installer
        );
        assert!(
            !TenantDeploymentsConfig::read(&config)
                .unwrap()
                .refresh_pending_installers
        );
        enabled["refresh_pending_installers"] = json!(true);
        let approval = json!({"operation_id":"a".repeat(32), "request_digest":"b".repeat(64)});
        enabled["installer_delivery_approvals"] = json!([approval]);
        std::fs::write(&config, enabled.to_string()).unwrap();
        let parsed = TenantDeploymentsConfig::read(&config).unwrap();
        assert!(parsed.refresh_pending_installers);
        assert_eq!(
            parsed.installer_delivery_approvals[&"a".repeat(32)],
            "b".repeat(64)
        );
        let mut ready = base.clone();
        ready["ready"] = json!({"gateway_trust_file": "trust.json",
            "authority_target_file": "authority.json"});
        std::fs::write(&config, ready.to_string()).unwrap();
        assert!(matches!(
            TenantDeploymentsConfig::read(&config).unwrap().ready,
            Some(super::super::ready::Config::Files(_))
        ));
        // Readiness from a generated installer's
        // retained binding, with no operator store or trust files.
        ready["ready"] = json!("installed");
        std::fs::write(&config, ready.to_string()).unwrap();
        assert!(matches!(
            TenantDeploymentsConfig::read(&config).unwrap().ready,
            Some(super::super::ready::Config::Installed)
        ));
        ready["ready"] = Value::Null;
        std::fs::write(&config, ready.to_string()).unwrap();
        assert!(
            TenantDeploymentsConfig::read(&config)
                .unwrap()
                .ready
                .is_none()
        );
        for change in [
            json!({"unknown": true}),
            json!({"auto_seed_installer": "true"}),
            json!({"auto_seed_installer": null}),
            json!({"refresh_pending_installers": null}),
            json!({"refresh_pending_installers": "true"}),
            json!({"installer_delivery_approvals": [approval]}),
            json!({"refresh_pending_installers": true, "installer_delivery_approvals": null}),
            json!({"refresh_pending_installers": true, "installer_delivery_approvals": [approval, approval]}),
            json!({"refresh_pending_installers": true, "installer_delivery_approvals": [
                {"operation_id":"A".repeat(32), "request_digest":"a".repeat(64)}]}),
            json!({"refresh_pending_installers": true, "installer_delivery_approvals": [
                {"operation_id":"a".repeat(32), "request_digest":"*"}]}),
            json!({"object": "../escape"}),
            json!({"object": "owner.json"}),
            json!({"ready": {"gateway_trust_file": "trust.json"}}),
            json!({"ready": {"gateway_trust_file": "t", "authority_target_file": "a", "writer_app": "w"}}),
            json!({"ready": "Installed"}),
            json!({"ready": "successor"}),
            json!({"ready": "installed "}),
            json!({"ready": "files"}),
            json!({"ready": ""}),
            json!({"ready": true}),
            json!({"ready": 1}),
            json!({"ready": ["installed"]}),
            json!({"ready": {"installed": true}}),
            json!({"ready": {}}),
        ] {
            let mut value = base.clone();
            for (name, field) in change.as_object().unwrap() {
                value[name] = field.clone();
            }
            std::fs::write(&config, value.to_string()).unwrap();
            let error = TenantDeploymentsConfig::read(&config).err().unwrap();
            assert!(error.starts_with("tenant_deployments_invalid"), "{error}");
        }
        std::fs::write(&config, vec![b' '; 70 * 1024]).unwrap();
        let error = TenantDeploymentsConfig::read(&config).err().unwrap();
        assert!(error.starts_with("tenant_deployments_invalid"), "{error}");
        let error = TenantDeploymentsConfig::read(&directory.path().join("missing"))
            .err()
            .unwrap();
        assert!(error.starts_with("tenant_deployments_invalid"), "{error}");
    }

    #[test]
    fn writer_publication_approvals_cannot_authorize_transfer_delivery_or_renewal() {
        let dir = tempfile::tempdir().unwrap();
        let (config, mut base) = runtime_files(dir.path());
        let target = dir.path().join("managed.json");
        let writer = "11111111-2222-4333-8444-555555555555";
        let controller = "66666666-7777-4888-8999-aaaaaaaaaaaa";
        let op = "a".repeat(32);
        let request = renewal_request(writer, &"b".repeat(64));
        let renewal = json!({"operation_id":op,"request":request});
        let mut publication = renewal.clone();
        publication["request"]["step"] = json!({"kind":"publish"});
        base["shared_key_file"] = Value::Null;
        base["target_file"] = json!(target);
        let open = |client: &str, entries: Value, extra: Value| {
            std::fs::write(
                &target,
                json!({"account":"acct","container":"control","prefix":"ops/","client_id":client})
                    .to_string(),
            )
            .unwrap();
            let mut doc = base.clone();
            doc["writer_publication_approvals"] = entries;
            doc.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            std::fs::write(&config, doc.to_string()).unwrap();
            TenantDeploymentsConfig::read(&config)?.open(&dir.path().join("admin"))
        };
        let entries = json!([publication]);
        let opened = open(controller, entries.clone(), json!({})).unwrap();
        assert_eq!(
            opened.0.writer_publications.as_ref().unwrap().controller,
            controller
        );
        assert!(opened.0.pending_refresh.is_none());
        assert!(opened.0.writer_renewals.is_none());
        assert!(!opened.0.legacy_refresh && opened.0.installer_delivery_approvals.is_empty());
        drop(opened);
        let live = json!({"watch_writer_publications":true});
        assert!(open("", json!([]), live.clone()).is_err());
        assert!(
            open(
                controller,
                json!([]),
                json!({"watch_writer_publications":"true"})
            )
            .is_err()
        );
        #[cfg(not(target_os = "linux"))]
        assert!(open(controller, json!([]), live).is_err());
        let watch = json!({"local_writer_transfers":[op]});
        drop(open(controller, entries.clone(), watch.clone()).unwrap());
        assert!(open(controller, json!([]), watch).is_err());
        for ids in [
            json!([op, op]),
            json!(["c".repeat(32)]),
            json!([{"operation_id":op}]),
        ] {
            assert!(
                open(
                    controller,
                    entries.clone(),
                    json!({"local_writer_transfers":ids})
                )
                .is_err()
            );
        }
        let mut different = renewal.clone();
        different["operation_id"] = json!("c".repeat(32));
        drop(
            open(
                controller,
                entries.clone(),
                json!({"pending_writer_renewals":[different]}),
            )
            .unwrap(),
        );
        assert!(open(writer, entries.clone(), json!({})).is_err());
        for extra in [
            json!({"ready":"successor"}),
            json!({"pending_writer_renewals":[renewal]}),
            json!({"refresh_pending_installers":true,
                "installer_delivery_approvals":[{"operation_id":op,"request_digest":request["request_digest"]}]}),
        ] {
            assert!(open(controller, entries.clone(), extra).is_err());
        }
        for bad in [
            json!([publication, publication]),
            json!([renewal]),
            json!([{"operation_id":"A".repeat(32),"request":publication["request"]}]),
        ] {
            assert!(open(controller, bad, json!({})).is_err());
        }
        for (field, value) in [
            ("ack_irreversible", json!(false)),
            ("request_digest", json!("*")),
            ("expected_lifecycle_generation", json!(0)),
            ("validator", json!("")),
            (
                "step",
                json!({"kind":"transfer","acknowledgement":request["step"]["acknowledgement"]}),
            ),
            ("step", json!({"kind":"publish","acknowledgement":{}})),
            ("step", json!({"kind":"publish_paired"})),
            (
                "step",
                json!({"kind":"publish_pending","acknowledgement":request["step"]["acknowledgement"]}),
            ),
        ] {
            let mut bad = entries.clone();
            bad[0]["request"][field] = value;
            assert!(open(controller, bad, json!({})).is_err(), "{field}");
        }
        let mut bad = entries;
        bad[0]["request"]["policy"]["target"]["client_id"] = Value::Null;
        assert!(open(controller, bad, json!({})).is_err());
    }

    #[test]
    fn pending_writer_renewals_are_exact_typed_and_bound_to_a_dedicated_controller() {
        let directory = tempfile::tempdir().unwrap();
        let (config, base) = runtime_files(directory.path());
        let writer = "11111111-2222-4333-8444-555555555555";
        let controller = "66666666-7777-4888-8999-aaaaaaaaaaaa";
        let request = renewal_request(writer, &"b".repeat(64));
        let renewal = |change: Value| {
            let mut request = request.clone();
            for (name, field) in change.as_object().unwrap() {
                request[name] = field.clone();
            }
            json!({"operation_id":"a".repeat(32),"request":request})
        };
        let write = |change: Value| {
            let mut value = base.clone();
            for (name, field) in change.as_object().unwrap() {
                value[name] = field.clone();
            }
            std::fs::write(&config, value.to_string()).unwrap();
            TenantDeploymentsConfig::read(&config)
        };
        // Absent or empty: nothing changes, and renewal alone never
        // enables legacy installer refresh or delivery.
        let parsed = write(json!({"pending_writer_renewals": []})).unwrap();
        assert!(parsed.pending_writer_renewals.is_empty());
        let parsed = write(json!({"pending_writer_renewals": [renewal(json!({}))]})).unwrap();
        assert!(!parsed.refresh_pending_installers);
        assert!(parsed.installer_delivery_approvals.is_empty());
        assert_eq!(
            parsed.pending_writer_renewals[&"a".repeat(32)]
                .review
                .request_digest,
            "b".repeat(64)
        );
        let other = json!({"operation_id":"c".repeat(32),"request_digest":"b".repeat(64)});
        let both = write(json!({"refresh_pending_installers": true,
            "installer_delivery_approvals": [other],
            "pending_writer_renewals": [renewal(json!({}))]}))
        .unwrap();
        assert_eq!(both.installer_delivery_approvals.len(), 1);
        assert_eq!(both.pending_writer_renewals.len(), 1);
        let init = json!({"operation_id":"a".repeat(32),"approval_sha256":"c".repeat(64)});
        let initial = json!({"pending_writer_renewals":[renewal(json!({}))],
            "pending_writer_initializations":[init]});
        assert!(
            write(initial.clone()).is_ok(),
            "a separate initial grant must pair with a renewal"
        );
        assert!(write(json!({"pending_writer_initializations":[init]})).is_err());
        for invalid in [
            Value::Null,
            json!([init, init]),
            json!([{"operation_id":"c".repeat(32),"approval_sha256":"c".repeat(64)}]),
            json!([{"operation_id":"a".repeat(32),"approval_sha256":"*"}]),
            json!([{"operation_id":"a".repeat(32),"approval_sha256":"C".repeat(64)}]),
            json!([{"operation_id":"a".repeat(32),"approval_sha256":"c".repeat(64),"request":request}]),
        ] {
            let mut bad = initial.clone();
            bad["pending_writer_initializations"] = invalid;
            assert!(write(bad).is_err());
        }
        let mut extra = renewal(json!({}));
        extra["note"] = json!(1);
        let mut step = renewal(json!({}));
        step["request"]["step"]["extra"] = json!(1);
        let mut unnamed = renewal(json!({}));
        unnamed["operation_id"] = json!("A".repeat(32));
        let same = json!({"operation_id":"a".repeat(32),"request_digest":"b".repeat(64)});
        let target = |field: &str, value: Value| {
            let mut policy = request["policy"].clone();
            policy["target"][field] = value;
            renewal(json!({"policy": policy}))
        };
        for change in [
            json!({"pending_writer_renewals": null}),
            json!({"pending_writer_renewals": {}}),
            json!({"pending_writer_renewals": [extra]}),
            json!({"pending_writer_renewals": [step]}),
            json!({"pending_writer_renewals": [unnamed]}),
            json!({"pending_writer_renewals": [{"operation_id":"a".repeat(32)}]}),
            json!({"pending_writer_renewals": [renewal(json!({})), renewal(json!({}))]}),
            json!({"refresh_pending_installers": true, "installer_delivery_approvals": [same],
                "pending_writer_renewals": [renewal(json!({}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"step": {"kind":"publish_pending",
                "acknowledgement": request["step"]["acknowledgement"]}}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"step": {"kind":"probe_writer",
                "acknowledgement": request["step"]["acknowledgement"]}}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"step": {"kind":"publish"}}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"ack_irreversible": false}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"validator": "v"}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"expected_lifecycle_generation": 0}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"policy":{"target":request["policy"]["target"]}}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"step":{"kind":"renew_pending",
                "acknowledgement":{"report_id":"d".repeat(64),"expected_epoch":"2","expected_revision":"e".repeat(32)}}}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"request_digest": "*"}))]}),
            json!({"pending_writer_renewals": [renewal(json!({"unknown": 1}))]}),
            json!({"pending_writer_renewals": [target("client_id", Value::Null)]}),
            json!({"pending_writer_renewals": [target("client_id", json!("writer"))]}),
            json!({"pending_writer_renewals": [target("client_id",
                json!("00000000-0000-0000-0000-000000000000"))]}),
            json!({"pending_writer_renewals": [target("endpoint",
                json!("http://127.0.0.1:10000/devstoreaccount1"))]}),
            json!({"pending_writer_renewals": [target("auth", json!("emulator_shared_key"))]}),
        ] {
            let error = write(change).err().unwrap();
            assert!(error.starts_with("tenant_deployments_invalid"), "{error}");
        }
        // Opening reuses bootstrap-writer's control read: the emulator,
        // shared-key fixture is refused, as is a writer acting as controller.
        let admin = directory.path().join("admin");
        let mut renewals = initial;
        renewals["ready"] = json!("successor");
        let error = write(renewals.clone()).unwrap().open(&admin).err().unwrap();
        assert!(error.starts_with("invalid_target"), "{error}");
        let managed = directory.path().join("managed.json");
        let open = |client: &str| {
            std::fs::write(
                &managed,
                json!({"account":"acct","container":"control","prefix":"ops/","client_id":client})
                    .to_string(),
            )
            .unwrap();
            let mut change = renewals.clone();
            change["target_file"] = json!(managed);
            change["shared_key_file"] = Value::Null;
            write(change).unwrap().open(&admin)
        };
        let error = open(&writer.to_uppercase()).err().unwrap();
        assert!(error.starts_with("tenant_deployments_invalid"), "{error}");
        let opened = open(controller).unwrap();
        assert!(matches!(
            opened.0.ready,
            Some((_, super::super::ready::Config::Successor))
        ));
        let (bound, renewals) = opened.0.writer_renewals.as_ref().unwrap();
        assert_eq!(bound, controller);
        assert_eq!(renewals.len(), 1);
        assert_eq!(
            opened.0.writer_initializations[&"a".repeat(32)],
            "c".repeat(64)
        );
        assert!(opened.0.pending_refresh.is_some() && !opened.0.legacy_refresh);
        drop(opened);
        // Without renewals the legacy settings open exactly as before.
        let legacy = write(json!({"refresh_pending_installers": true}))
            .unwrap()
            .open(&admin)
            .unwrap();
        assert!(legacy.0.writer_renewals.is_none());
        assert!(legacy.0.pending_refresh.is_some() && legacy.0.legacy_refresh);
        drop(legacy);
        let plain = write(json!({})).unwrap().open(&admin).unwrap();
        assert!(plain.0.pending_refresh.is_none());
    }

    fn renewal_request(writer: &str, digest: &str) -> Value {
        json!({"request_digest":digest,"expected_lifecycle_generation":3,
            "validator":"abcdefgh2345","ack_irreversible":true,
            "policy":{"target":{"account":"acct","container":"data","prefix":"tenants/test/","client_id":writer},
              "enabled":true,"drill_every":0,"archive":{"enabled":true},
              "disposable_writer":{"max_unarchived_commits":8,"max_unarchived_bytes":1048576}},
            "step":{"kind":"renew_pending","acknowledgement":
                {"report_id":"d".repeat(64),"expected_epoch":"1","expected_revision":"e".repeat(32)}}})
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_descriptor_inherited_during_work_does_not_block_the_next_command() {
        let directory = tempfile::tempdir().unwrap();
        let acquire = || hold_admin_dir(directory.path(), USAGE);
        let (_, lock) = acquire().unwrap();
        // A concurrent fork inherits the same open file description.
        let inherited = lock.file.try_clone().unwrap();
        assert_eq!(acquire().unwrap_err().code, "admin_dir_busy");
        drop(lock);
        let next = acquire().unwrap();
        drop(inherited);
        assert_eq!(acquire().unwrap_err().code, "admin_dir_busy");
        drop(next);
    }

    #[test]
    fn an_opened_runtime_holds_the_admin_directory_against_the_cli() {
        let directory = tempfile::tempdir().unwrap();
        let (config, value) = runtime_files(directory.path());
        let admin = directory.path().join("admin");
        let opened = TenantDeploymentsConfig::read(&config)
            .unwrap()
            .open(&admin)
            .unwrap();
        // The CLI would otherwise change tenants.json under the server.
        let args: Vec<OsString> = [
            "status",
            "--operation",
            "0",
            "--target-file",
            value["target_file"].as_str().unwrap(),
            "--object",
            "control/state.json",
            "--admin-dir",
            admin.to_str().unwrap(),
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let error = command_line(&args).unwrap_err();
        assert!(error.starts_with("admin_dir_busy"), "{error}");
        let error = TenantDeploymentsConfig::read(&config)
            .unwrap()
            .open(&admin)
            .err()
            .unwrap();
        assert!(error.starts_with("admin_dir_busy"), "{error}");
        drop(opened);
        assert!(
            TenantDeploymentsConfig::read(&config)
                .unwrap()
                .open(&admin)
                .is_ok()
        );
    }

    #[test]
    fn an_opened_runtime_serves_the_routes_with_admin_authentication() {
        let directory = tempfile::tempdir().unwrap();
        let (config, _) = runtime_files(directory.path());
        let opened = TenantDeploymentsConfig::read(&config)
            .unwrap()
            .open(&directory.path().join("admin"))
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let unconfigured = fixture_with(false, Some(TOKEN));
        let path = "/v1/admin/tenant-deployment-operations/not-an-operation";
        let (status, body) = runtime.block_on(unconfigured.call("GET", path, None));
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "tenant_deployments_not_configured");
        let mut served = fixture_with(false, Some(TOKEN));
        served.app = crate::server::configured_routes(
            served
                .service
                .clone()
                .with_managed_tenant_deployments(&opened),
        );
        // Refused before the store is contacted.
        let (status, body) = runtime.block_on(served.call("GET", path, None));
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "operation_not_found");
        let open = fixture_with(false, None);
        let open_app = crate::server::configured_routes(
            open.service
                .clone()
                .with_managed_tenant_deployments(&opened),
        );
        let served = Fixture {
            app: open_app,
            ..open
        };
        let (status, body) = runtime.block_on(served.call_as(None, "GET", path, None));
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"]["code"], "admin_auth_required");
        drop(served);
        drop(runtime);
    }
}
