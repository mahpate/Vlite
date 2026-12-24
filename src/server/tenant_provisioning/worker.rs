//! design-tenant-provisioning EPIC-009 ITEM-022: the control worker.
//!
//! Without an operation ID, `vlite-server tenant-deployment work` selects
//! at most one accepted create. A create that passes the gates is claimed
//! through the operation journal's compare-and-swap for one provision
//! attempt through the ARM port ([`aca::Arm`]).
//!
//! - Before a new claim or deployment action (not before live reads), the
//!   reservation must be held and uncancelled, the retained profile must
//!   resolve ([`aca::Profile::resolve`]; every kind but create is
//!   `profile_unsupported`) and agree with the accepted resource inventory.
//!   The create's archive target binding must be reloaded exactly
//!   ([`archive_target::writer`]: `archive_target_unbound`,
//!   `archive_target_mismatch`, `archive_target_stale`,
//!   `archive_target_identity_mismatch`).
//!   [`aca::preflight`] checks qualification, quota and budget. Production
//!   resolves the operator's record and live usage ([`Proofs::production`]);
//!   missing qualification refuses first. An encrypted (`secret_reference`)
//!   create then refuses `seed_key_provenance_unproven`
//!   ([`aca::Preflighted::seed_gate`], as the driver would), leaving a
//!   new claim for `seed-writer`. Only then is the production adapter
//!   ([`production_arm`], ITEM-020's `ArmClient`) built, and an operation
//!   with no journaled step that would need a new create the adapter
//!   cannot make ([`aca::Arm::dispatches_new_creates`]; production needs
//!   live isolation and operation-bound names) refuses
//!   `create_primitive_unproven`. Claiming first
//!   would strand the operation: no later attempt can take it over without
//!   an `ActuatorStopped` proof (OD-002). A resumed attempt polls and
//!   settles its journaled creates; an unsupported new create is still
//!   refused unrecorded by [`aca::Driver`], with its claim standing.
//! - Exactly one claim: an operation another attempt claimed first, or won
//!   in a race, refuses `actuator_fence_unproven` (naming the holder before
//!   any other gate); the worker does not try another operation.
//! - A claim is never released: whatever the outcome, the operation stays
//!   claimed by its attempt, so `failed` is not retryable until OD-002.
//! - No retries: [`aca::Driver::provision`] journals each dispatch before
//!   it is sent and settles it only from an exact readback, so an unknown
//!   cloud outcome stays an uncertain step and is reported `unknown`, never
//!   success.
//! - No routes: the worker never publishes a route. Its only control-state
//!   write is the release sweep ([`release_cancelled`], ITEM-024), which
//!   finishes a sealed cancellation whose release failed and runs before
//!   selection. Only the activation compare-and-swap ([`activate_create`])
//!   publishes a route, and it needs readiness and delivery proofs nothing
//!   here produces.
//! - Reader changes ([`readers`], EPIC-005): never auto-selected, so a
//!   reader change can never starve a create. Named here, a present
//!   `set_readers` change runs the reader composition
//!   ([`readers::run`]): after the held
//!   and claim gates it rereads the tenant's store-bound archive record,
//!   its control projection, the verified create's writer apps and the
//!   administrator's stored, create-only reader approval of the change's
//!   exact pair at that deployment and generation
//!   ([`archive_target::for_reader`]), checks them against the change
//!   ([`reader_inputs::resolve`]; no stored approval
//!   `reader_approval_unavailable`). Managed enrollment reads the approved
//!   archive as the controller. Changes that pass preflight still
//!   refuse `pin_scope_unproven` before the claim. This entry point has
//!   no pin scope or fleet observation source. [`readers::work_readers`]
//!   composes the same gates with explicitly supplied evidence.
use super::*;

mod readers;
#[cfg(all(test, target_os = "linux"))]
pub(super) use readers::tests::exercise_installed_reader;
#[cfg(all(test, target_os = "linux"))]
pub(super) use readers::{Evidence as ReaderEvidence, Observer as ReaderObserver, work_readers};

/// Poll budget for one cloud operation. `Driver` does not sleep between
/// polls, so the production adapter's `poll` must pace itself.
const POLLS: usize = 30;

/// The preflight proofs: either fixed (tests; production's default has
/// none and refuses) or resolved per profile from the production source
/// ([`aca::preflight_evidence`]), each bound to the profile it covers.
#[derive(Default)]
pub(super) struct Proofs {
    pub(super) qualification: Option<aca::Qualification>,
    pub(super) quota: Option<aca::QuotaProof>,
    pub(super) budget: Option<aca::BudgetApproval>,
    pub(super) source: Option<(aca::preflight_evidence::Source, u64)>,
}

impl Proofs {
    /// The operator's preflight record under the locked `admin_dir`, and
    /// live usage reads as `client_id`, at `now_ms`.
    pub(super) fn production(
        admin_dir: &std::path::Path,
        client_id: Option<String>,
        now_ms: u64,
    ) -> Self {
        Self {
            source: Some((
                aca::preflight_evidence::Source::production(admin_dir, client_id),
                now_ms,
            )),
            ..Self::default()
        }
    }

    /// [`aca::preflight`] with these proofs, resolved for `profile` first
    /// when they come from a source.
    pub(super) fn preflight(&self, profile: aca::Profile) -> Result<aca::Preflighted, ApiError> {
        match &self.source {
            None => aca::preflight(
                profile,
                self.qualification.as_ref(),
                self.quota.as_ref(),
                self.budget.as_ref(),
            ),
            Some((source, now_ms)) => {
                let resolved = source.resolve(&profile, *now_ms)?;
                aca::preflight(
                    profile,
                    resolved.qualification.as_ref(),
                    resolved.quota.as_ref(),
                    resolved.budget.as_ref(),
                )
            }
        }
    }
}

/// Builds the ARM port for one profile's desired resource bodies. The
/// operation ID is given only when every app the profile owns is named for
/// it ([`aca::Profile::require_bound_creates`]): the precondition for an
/// adapter that dispatches new creates
/// ([`arm::ArmClient::with_bound_creates`]).
pub(super) type Adapter<'a> = dyn Fn(Option<&str>, &BTreeMap<String, Value>) -> Built + 'a;

/// A built ARM port.
pub(super) type Built = Result<Box<dyn aca::Arm>, ApiError>;

/// The production ARM adapter: ITEM-020's [`arm::ArmClient`] for the
/// profile's desired bodies, authenticating as the platform managed
/// identity (`client_id` selects a user-assigned one). Building it sends
/// nothing but the isolation reads below; tokens are fetched on the first
/// call. The operation-bound PUT ([`arm::ArmClient::with_bound_creates`])
/// is an upsert that can overwrite an app a competing creator made after
/// the pre-read, and its `systemData.createdBy` readback names only the
/// identity. So it binds an adapter only when the operator's preflight
/// record under `admin_dir` declares an isolation boundary, a live RBAC
/// read proves it now ([`aca::isolation::prove`]), and every desired body
/// lies inside that boundary's resource group; the PUT's token must then
/// carry the proven actuator ([`arm::ArmClient::with_actuator`]). Without
/// a declared boundary it stays unbound (`create_primitive_unproven`); a
/// declared boundary that does not prove, or a body outside it, refuses
/// building (`isolation_unproven`). Trusted administrators of the boundary
/// remain a stated trust assumption, not something this fences.
///
/// With `reader_tokens` (the admin's custody-backed tenant reader tokens), a
/// bound adapter for an operation also sends a reader's declared secrets on
/// its create ([`arm::ArmClient::with_reader_source`]). An unbound reader
/// profile gets readback only; staging still refuses (`reader_secret_source_unproven`).
/// The reader worker reaches the adapter only past OD-006 preflight and its
/// pin scope (`pin_scope_unproven` while production supplies none), so this
/// source is dormant in production until those gates prove.
pub(super) fn production_arm(
    client_id: Option<String>,
    admin_dir: Option<std::path::PathBuf>,
    reader_tokens: Option<arm::ReaderTokens>,
) -> impl Fn(Option<&str>, &BTreeMap<String, Value>) -> Built {
    move |operation_id, bodies| {
        let identity = crate::server::cloud_backup::azure::IdentitySource::from_env;
        // An existing reader is not this operation's bound create. Keep
        // its exact body for readback, without opening a credential source.
        let reader = bodies
            .values()
            .any(|body| matches!(aca::reader_delivery(body), Ok(Some(_))));
        if operation_id.is_none() && reader {
            return Ok(Box::new(arm::ArmClient::reader_readback(
                bodies.clone(),
                identity(),
                client_id.clone(),
            )?));
        }
        let (Some(operation_id), Some(directory)) = (operation_id, &admin_dir) else {
            return Ok(Box::new(arm::ArmClient::new(
                bodies.clone(),
                identity(),
                client_id.clone(),
            )?));
        };
        // Only an operation-bound adapter with custody-backed reader tokens
        // may send a reader's declared secrets; any other keeps refusing them.
        let client = match reader_tokens.as_ref().filter(|_| reader) {
            Some(tokens) => arm::ArmClient::with_reader_source(
                bodies.clone(),
                identity(),
                client_id.clone(),
                tokens.clone(),
            )?,
            None => arm::ArmClient::new(bodies.clone(), identity(), client_id.clone())?,
        };
        let source = aca::preflight_evidence::Source::production(directory, client_id.clone());
        Ok(Box::new(bind(client, operation_id, bodies, || {
            source.isolation()
        })?))
    }
}

/// The production writer key delivery adapter: [`production_arm`]'s
/// isolation binding for the one `writer` body of `operation_id`. Refused
/// (`create_primitive_unproven`) unless the preflight record under
/// `admin_dir` declares an isolation boundary that a live RBAC read proves
/// now, with `writer` inside it ([`arm::ArmClient::key_delivery`]).
pub(super) fn delivery_arm(
    client_id: Option<String>,
    admin_dir: &std::path::Path,
    operation_id: &str,
    writer: &str,
    body: &Value,
) -> Result<arm::ArmClient, ApiError> {
    let bodies = BTreeMap::from([(writer.to_owned(), body.clone())]);
    let client = arm::ArmClient::for_key_delivery(
        bodies.clone(),
        crate::server::cloud_backup::azure::IdentitySource::from_env(),
        client_id.clone(),
    )?;
    let source = aca::preflight_evidence::Source::production(admin_dir, client_id);
    bind(client, operation_id, &bodies, || source.isolation())
}

/// ITEM-010: where a reviewed successor's writer key delivery binds
/// ([`successor_delivery`]): the locked admin directory holding the
/// preflight record, and the controller's managed identity client ID.
pub(super) struct Environment<'a> {
    pub(super) admin_dir: &'a std::path::Path,
    pub(super) controller: &'a str,
    #[cfg(test)]
    pub(super) simulated: Option<(&'a Simulated, &'a dyn Fn())>,
}

/// Test-only overrides of an [`Environment`]: a loopback ARM base, its
/// identity endpoint (and header), and the isolation evidence standing in
/// for the record's live proof; the production source is never read, so a
/// simulated environment cannot reach Azure, and `None` binds nothing.
#[cfg(test)]
pub(super) struct Simulated {
    pub(super) base: String,
    pub(super) identity: (String, String),
    pub(super) isolation: Option<aca::isolation::Isolated>,
}

#[cfg(test)]
impl Simulated {
    pub(super) fn identity(&self) -> crate::server::cloud_backup::azure::IdentitySource {
        crate::server::cloud_backup::azure::IdentitySource::Platform {
            endpoint: self.identity.0.clone(),
            header: self.identity.1.clone(),
        }
    }
}

/// Kept on the stack for one operation. Live RBAC can take longer than a
/// Pending publication, so let the renewal worker run throughout the read.
pub(super) struct Prepared<'a> {
    environment: &'a Environment<'a>,
    operation: &'a str,
    record: &'a aca::preflight_evidence::SuccessorRecord<'a>,
    isolation: Option<aca::isolation::Isolated>,
}

impl Environment<'_> {
    pub(super) fn with_isolation<T>(
        &self,
        operation: &str,
        run: impl FnOnce(Prepared<'_>) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let source = aca::preflight_evidence::Source::production(
            self.admin_dir,
            Some(self.controller.to_owned()),
        );
        let record = source.successor_record()?;
        let prove = || {
            #[cfg(test)]
            if let Some((simulated, during_read)) = self.simulated {
                during_read();
                return Ok(simulated.isolation.clone());
            }
            record.isolation()
        };
        let isolation = prove()?;
        record.unchanged()?;
        run(Prepared {
            environment: self,
            operation,
            record: &record,
            isolation,
        })
    }

    fn successor_client(
        &self,
        successor: &super::seed::custody::delivery::Successor<'_>,
    ) -> Result<arm::ArmClient, ApiError> {
        let controller = Some(self.controller.to_owned());
        #[cfg(test)]
        if let Some((simulated, _)) = self.simulated {
            return arm::ArmClient::successor_for_test(
                &simulated.base,
                successor,
                simulated.identity(),
                controller,
            );
        }
        arm::ArmClient::for_successor(
            successor,
            crate::server::cloud_backup::azure::IdentitySource::from_env(),
            controller,
        )
    }
}

/// ITEM-010: the reviewed `successor`'s sealed writer key delivery, served
/// to `deliver` and dropped with it: [`delivery_arm`]'s isolation binding
/// of the original operation's one writer body, built only for the
/// successor's generated volumes ([`arm::ArmClient::for_successor`]), read
/// as the controller and pinned to its six runtime files
/// ([`arm::KeyDelivery::bind_successor`]). Refused before any request
/// (`create_primitive_unproven`) unless the preflight record under the
/// locked admin directory declares a boundary that a live RBAC read proves
/// now, with the writer inside it.
pub(super) fn successor_delivery<T>(
    prepared: &Prepared<'_>,
    successor: &super::seed::custody::delivery::Successor<'_>,
    deliver: impl FnOnce(
        &dyn super::seed::custody::delivery::Transport,
        &aca::preflight_evidence::SuccessorRecord<'_>,
        &dyn aca::preflight_evidence::Usages,
    ) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    if prepared.operation != successor.operation_id() {
        return Err(super::conflict(
            "isolation_unproven",
            "the isolation read was for another writer operation",
        ));
    }
    prepared.record.unchanged()?;
    let client = prepared.environment.successor_client(successor)?;
    let bodies = BTreeMap::from([(successor.writer().to_owned(), successor.body().clone())]);
    let client = bind(client, successor.operation_id(), &bodies, || {
        Ok(prepared.isolation.clone())
    })?;
    let mut delivery = client.key_delivery(&successor.owner())?;
    delivery.bind_successor(successor.files())?;
    deliver(&delivery, prepared.record, &client)
}

/// Binds `client` to `operation_id`'s creates when `isolation` proves a
/// boundary containing every body; unbound when none is declared.
fn bind(
    client: arm::ArmClient,
    operation_id: &str,
    bodies: &BTreeMap<String, Value>,
    isolation: impl FnOnce() -> Result<Option<aca::isolation::Isolated>, ApiError>,
) -> Result<arm::ArmClient, ApiError> {
    let Some(isolated) = isolation()? else {
        return Ok(client);
    };
    if !bodies.iter().all(|(id, body)| {
        aca::isolation::contains(&isolated, id)
            && (matches!(aca::at(body, &["identity"]), Ok(None))
                || reader_inputs::identity(body).is_ok_and(|workload| {
                    isolated
                        .workload_identities
                        .contains(&workload.to_ascii_lowercase())
                }))
    }) {
        return Err(super::conflict(
            "isolation_unproven",
            "a desired resource or workload identity lies outside the proven isolation boundary",
        ));
    }
    Ok(client
        .with_bound_creates(operation_id)?
        .with_actuator(&isolated.actuator_object_id))
}

/// The job name of `--aca-job`, an exact ACA Job resource ID
/// `/subscriptions/{sub}/resourceGroups/{rg}/providers/Microsoft.App/jobs/{job}`
/// as `New-VLiteHaWorkerJobTemplate` renders it from the validated
/// deployment config: the subscription and resource group are the
/// deployment's path components (1..64 and 1..90 of
/// `[A-Za-z0-9][A-Za-z0-9_.-]*`, not ending in `.`), the job a lowercase
/// ACA name of 3..32 without consecutive or trailing hyphens. The literal
/// segments are case-sensitive. Anything else is `None`.
pub(super) fn aca_job_name(id: &str) -> Option<&str> {
    let rest = id.strip_prefix("/subscriptions/")?;
    let (subscription, rest) = rest.split_once("/resourceGroups/")?;
    let (group, job) = rest.split_once("/providers/Microsoft.App/jobs/")?;
    let component = |value: &str, max: usize| {
        (1..=max).contains(&value.len())
            && value.starts_with(|c: char| c.is_ascii_alphanumeric())
            && !value.ends_with('.')
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    let lower_alnum = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let job_ok = (3..=32).contains(&job.len())
        && job.starts_with(|c: char| c.is_ascii_lowercase())
        && job
            .split('-')
            .all(|part| !part.is_empty() && part.chars().all(lower_alnum));
    (component(subscription, 64) && component(group, 90) && job_ok).then_some(job)
}

/// A fresh attempt ID per invocation, so no two workers share one.
///
/// Run with its configured job (`job`, the name from `--aca-job`), it also
/// carries a label, `@aca-execution:<execution>`, with the execution name
/// ACA injects, but only when the injected job name is that configured job.
/// An operator can then match a held claim (`actuator_fence_unproven` names
/// its holder) to that execution's status and logs. The label is
/// unattested: any process can set those variables and pass `--aca-job`,
/// and the claim records nothing that binds the holder to the execution.
/// A stop request or terminal execution status also does not prove that the
/// old principal cannot submit another ARM mutation or that its already
/// admitted mutations are terminal and reconciled. Nothing may treat the
/// label as binding the attempt to an execution or as takeover evidence
/// (OD-002). Takeover still needs `ActuatorStopped`.
pub(super) fn attempt_id(job: Option<&str>) -> Result<String, ApiError> {
    attempt_id_from(job, |name| std::env::var(name).ok())
}

fn attempt_id_from(
    job: Option<&str>,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<String, ApiError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(internal)?;
    let mut id = format!("worker-{}", hex(&bytes));
    if let Some(execution) = job.and_then(|job| execution_label(job, &lookup)) {
        id.push_str("@aca-execution:");
        id.push_str(&execution);
    }
    Ok(id)
}

/// `CONTAINER_APP_JOB_EXECUTION_NAME` when `CONTAINER_APP_JOB_NAME` is the
/// configured, well-formed `job` and the execution is `<job>-<suffix>`;
/// anything else is no label. The shapes match the measurement gateway's
/// `job_identity`: a job name of at most 32 characters, a lowercase
/// alphanumeric suffix of 1..32.
fn execution_label(job: &str, lookup: &impl Fn(&str) -> Option<String>) -> Option<String> {
    if lookup("CONTAINER_APP_JOB_NAME")?.as_str() != job {
        return None;
    }
    let execution = lookup("CONTAINER_APP_JOB_EXECUTION_NAME")?;
    let lower_alnum = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let job_ok = (1..=32).contains(&job.len())
        && job.starts_with(|c: char| c.is_ascii_lowercase())
        && job.chars().all(|c| lower_alnum(c) || c == '-');
    let suffix = execution.strip_prefix(job)?.strip_prefix('-')?;
    (job_ok && (1..=32).contains(&suffix.len()) && suffix.chars().all(lower_alnum))
        .then_some(execution)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// Every profile resource is created or verified and settled in the
    /// journal. The operation still needs its activation.
    Provisioned,
    /// A reader change sealed `succeeded` by the reader driver: the fleet
    /// was observed eligible and the endpoint published (writer-only) with
    /// its receipt, then the slot was released.
    Applied,
    /// Refused before anything was dispatched: by a gate or by the claim.
    /// Also a resumed attempt that settled its journaled steps and then
    /// reached a new create (or, for a reader change, a new update) the
    /// adapter cannot make: it was neither recorded nor dispatched, and
    /// the claim and settled steps stand.
    Blocked,
    /// The attempt ended unprovisioned with every journaled step settled.
    /// The operation stays claimed by this attempt.
    Failed,
    /// Something may have taken effect: a journaled step stays uncertain,
    /// or the claim's own write outcome is unknown.
    Unknown,
}

impl Outcome {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Provisioned => "provisioned",
            Self::Applied => "applied",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

/// One invocation's attempt on the operation it selected.
pub(super) struct Attempt {
    pub(super) intent: Intent,
    pub(super) outcome: Outcome,
    /// Why the operation was not provisioned.
    pub(super) error: Option<ApiError>,
}

/// One worker invocation (blocking): `operation`, or else the first
/// unclaimed create (ordinary before custody-only, then ascending ID) that holds an uncancelled reservation,
/// gets exactly one attempt as `attempt`. None: nothing to claim. An error
/// means no operation was selected (an unknown ID, or a store or record
/// that could not be read): nothing was claimed or dispatched.
#[allow(clippy::too_many_arguments)]
pub(super) fn work(
    objects: &Objects,
    ops: &Operations,
    proofs: &Proofs,
    adapter: &Adapter<'_>,
    operation: Option<&str>,
    attempt: &str,
    now: u64,
) -> Result<Option<Attempt>, ApiError> {
    let Some(loaded) = select(objects, ops, operation)? else {
        return Ok(None);
    };
    let (result, done) = match loaded.intent.kind() {
        // Resolve production evidence only after reloading the Create binding.
        Kind::SetReaders => (
            readers::run(objects, ops, proofs, None, adapter, &loaded, attempt, now),
            Outcome::Applied,
        ),
        _ => (
            run(objects, ops, proofs, adapter, &loaded, attempt),
            Outcome::Provisioned,
        ),
    };
    let (outcome, error) = match result {
        Ok(()) => (done, None),
        Err((outcome, error)) => (outcome, Some(error)),
    };
    Ok(Some(Attempt {
        intent: loaded.intent,
        outcome,
        error,
    }))
}

/// ITEM-024: the release sweep. A cancellation is sealed before its slot
/// is released, so a release that failed after the seal leaves the slot
/// reserved with the cancellation requested, and [`select`] never revisits
/// the closed journal. For each such slot whose holder sealed a `Cancelled`
/// terminal record, this runs the same idempotent [`Operations::release`]
/// an admin cancel would: it reuses the stored seal and releases only a
/// slot still `Reserved` by that operation with the cancellation requested
/// and no receipt (`release_lifecycle`). It never seals, never touches an
/// activated, unsealed or other operation's slot, and does not change the
/// lifecycle generation. `released` is told of each release it confirms.
/// An error stops the sweep: an unreadable record, or a release whose
/// outcome stays unconfirmed while the operation still holds the slot.
pub(super) fn release_cancelled(
    objects: &Objects,
    ops: &Operations,
    now: u64,
    mut released: impl FnMut(&Intent),
) -> Result<(), ApiError> {
    let (snapshot, _) = objects.read()?;
    for entry in snapshot.lifecycles() {
        let Slot::Reserved {
            operation_id,
            cancellation_requested: true,
            receipt: None,
            ..
        } = &entry.slot
        else {
            continue;
        };
        // Unsealed: the cancellation is still running; not ours to end.
        if !matches!(
            ops.terminal(operation_id).map_err(|mut error| {
                error.message = format!(
                    "{}; cannot read terminal record for operation {operation_id}",
                    error.message
                );
                error
            })?,
            Some(Terminal {
                outcome: TerminalOutcome::Cancelled,
                ..
            })
        ) {
            continue;
        }
        let intent = ops
            .load(operation_id)
            .map_err(|mut error| {
                error.message = format!("{}; cannot load operation {operation_id}", error.message);
                error
            })?
            .intent;
        if !admin::can_finish_cancel(Some(&TerminalOutcome::Cancelled), holds(&snapshot, &intent)) {
            // The slot names this operation, so its record must agree.
            let mut error = state_invalid();
            error.message = format!("{}; operation {operation_id}", error.message);
            return Err(error);
        }
        match ops.release(objects, &intent, now) {
            Ok(_) => released(&intent),
            Err(mut error) => {
                // A slot the operation no longer holds was ended by someone
                // else (it leaves `Reserved` only through a release): there
                // is nothing left to release, and nothing to claim.
                if let Ok((current, _)) = objects.read()
                    && holds(&current, &intent).is_none()
                {
                    continue;
                }
                error.message = format!(
                    "{}; the release of sealed cancellation {operation_id} is unconfirmed",
                    error.message
                );
                return Err(error);
            }
        }
    }
    Ok(())
}

fn provisionable(snapshot: &Snapshot, intent: &Intent) -> bool {
    matches!(
        holds(snapshot, intent),
        Some(Slot::Reserved {
            cancellation_requested: false,
            ..
        })
    )
}

fn select(
    objects: &Objects,
    ops: &Operations,
    operation: Option<&str>,
) -> Result<Option<Loaded>, ApiError> {
    if let Some(id) = operation {
        // Also keeps a caller-chosen ID out of object names.
        if !is_hex(id, 32) {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "operation_not_found",
                "no such operation",
            ));
        }
        return ops.load(id).map(Some);
    }
    let (snapshot, _) = objects.read()?;
    let page = ops.ids(None, OPERATION_LIST_MAX_OBJECTS)?;
    if page.next_after.is_some() {
        return Err(unavailable());
    }
    let mut needs_custody = None;
    for id in page.ids {
        let journal = ops.journal(&id)?;
        if journal.attempt.is_some() || journal.closed {
            continue;
        }
        // Fails closed: an unreadable record stops the scan.
        let loaded = ops.load(&id)?;
        if loaded.intent.kind() == Kind::Create && provisionable(&snapshot, &loaded.intent) {
            // Only the locked administrator can seed encrypted creates.
            // Keep the first for diagnostics if no ordinary create exists.
            // An invalid profile must still reach run's normal refusal.
            if aca::Profile::resolve(&loaded)
                .is_ok_and(|profile| profile.seed_key_version().is_some())
            {
                needs_custody.get_or_insert(loaded);
                continue;
            }
            return Ok(Some(loaded));
        }
    }
    Ok(needs_custody)
}

/// Every gate, then the claim, then one provision; never a retry.
fn run(
    objects: &Objects,
    ops: &Operations,
    proofs: &Proofs,
    adapter: &Adapter<'_>,
    loaded: &Loaded,
    attempt: &str,
) -> Result<(), (Outcome, ApiError)> {
    let blocked = |error: ApiError| (Outcome::Blocked, error);
    let intent = &loaded.intent;
    let (snapshot, _) = objects.read().map_err(blocked)?;
    let journal = ops.journal(&intent.operation_id).map_err(blocked)?;
    if journal.closed || !provisionable(&snapshot, intent) {
        return Err(blocked(conflict(
            "operation_not_provisionable",
            "the operation does not hold an uncancelled reservation",
        )));
    }
    // Named before any gate, so a later gate cannot mask why it can never
    // proceed without an `ActuatorStopped` proof (OD-002).
    if let Some(holder) = journal
        .attempt
        .as_deref()
        .filter(|holder| *holder != attempt)
    {
        return Err(blocked(ApiError::new(
            StatusCode::CONFLICT,
            "actuator_fence_unproven",
            format!("the operation is claimed by attempt {holder}, which is not proven stopped"),
        )));
    }
    let profile = aca::Profile::resolve(loaded).map_err(blocked)?;
    if let Payload::Create { resources, .. } = &intent.payload {
        let accepted: BTreeSet<_> = resources.iter().map(|id| id.to_ascii_lowercase()).collect();
        let planned: BTreeSet<_> = profile
            .bodies()
            .keys()
            .map(|id| id.to_ascii_lowercase())
            .collect();
        if accepted.len() != resources.len() || accepted != planned {
            return Err(blocked(conflict(
                "profile_resource_mismatch",
                "the writer profile does not match the accepted resource inventory",
            )));
        }
    }
    // The create's archive target, reloaded from its create-only binding
    // (never from a request) and checked against the writer profile,
    // before any proof, adapter or claim.
    archive_target::writer(ops, loaded, &profile).map_err(blocked)?;
    let bodies = profile.bodies().clone();
    let bound = profile
        .require_bound_creates(&intent.operation_id)
        .is_ok()
        .then_some(intent.operation_id.as_str());
    let preflighted = proofs.preflight(profile).map_err(blocked)?;
    // The driver refuses an encrypted create whatever the attempt, so a
    // claim here would only fence out that create's own `seed-writer`:
    // refuse it the same way first, before the adapter and the claim.
    preflighted
        .seed_gate(&intent.operation_id)
        .map_err(blocked)?;
    let arm = adapter(bound, &bodies).map_err(blocked)?;
    // A journal with no step has no persisted handle to resume, so the
    // attempt could only dispatch new creates: refuse those the adapter
    // cannot make before the claim and any port call, leaving it retryable.
    // Any journaled step (this attempt's own) resumes as before.
    if journal.steps.is_empty() && preflighted.creates() && !arm.dispatches_new_creates() {
        return Err(blocked(ApiError::new(
            StatusCode::CONFLICT,
            "create_primitive_unproven",
            format!(
                "the ARM adapter has no proven create-only primitive; {}",
                unclaimed(journal.attempt.as_deref() == Some(attempt))
            ),
        )));
    }
    let driver =
        aca::Driver::new(ops, &*arm, intent, attempt, None, POLLS).map_err(claim_refused)?;
    driver
        .provision(objects, &preflighted)
        .map_err(|error| claimed(ops, intent, attempt, error))
}

/// How a refusal before the claim ends. `held`: this attempt already holds
/// the claim (a same-attempt run with no journaled step), which stands;
/// the refusal only avoided a new one.
fn unclaimed(held: bool) -> &'static str {
    if held {
        "no new claim was made; this attempt's existing claim stands"
    } else {
        "nothing was claimed"
    }
}

/// A refused claim: blocked, unless the claim's own write may have landed.
fn claim_refused(error: ApiError) -> (Outcome, ApiError) {
    let outcome = if outcome_unknown(&error) {
        Outcome::Unknown
    } else {
        Outcome::Blocked
    };
    (outcome, error)
}

/// An error after the claim: the claim stands whatever the outcome.
fn claimed(
    ops: &Operations,
    intent: &Intent,
    attempt: &str,
    mut error: ApiError,
) -> (Outcome, ApiError) {
    let outcome = match ended(ops, &intent.operation_id, &error) {
        // The driver refused a new create or update before recording it,
        // with every journaled step settled: nothing of this run is
        // uncertain.
        Outcome::Failed
            if matches!(
                error.code,
                "create_primitive_unproven" | "update_fence_unproven"
            ) =>
        {
            Outcome::Blocked
        }
        outcome => outcome,
    };
    error.message = format!(
        "{}; the operation stays claimed by attempt {attempt} until it is proven stopped",
        error.message
    );
    (outcome, error)
}

/// An attempt that ended in `error` failed only if the journal proves every
/// step settled; anything else is unknown.
fn ended(ops: &Operations, operation_id: &str, error: &ApiError) -> Outcome {
    if outcome_unknown(error) {
        return Outcome::Unknown;
    }
    match ops.journal(operation_id) {
        Ok(journal)
            if journal
                .steps
                .iter()
                .all(|step| matches!(step.outcome, StepOutcome::Settled { .. })) =>
        {
            Outcome::Failed
        }
        _ => Outcome::Unknown,
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn installer_test_proofs() -> Proofs {
    tests::full()
}

/// A moved authority permits a fresh attempt only before recording.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn exercise_reader_update(
    (objects, ops): (&Objects, &Operations),
    evidence: &ReaderEvidence,
    original: &reader_inputs::Resolved,
    change: &reader_inputs::Resolved,
    operation: &str,
    attempt: &str,
    during_record: bool,
) {
    let run = |adapter: &Adapter<'_>| {
        let result = work_readers(
            objects,
            ops,
            &tests::full(),
            evidence,
            adapter,
            operation,
            attempt,
            crate::server::serve_mode::unix_ms(),
        )
        .unwrap();
        result.error.map(|e| e.code)
    };
    let (before, version) = objects.read().unwrap();
    let mut withdrawn = before.record_for(&original.tenant_id).unwrap().clone();
    assert_eq!(withdrawn.reader.take().as_ref(), Some(&original.endpoint));
    assert_eq!(
        run(&production_arm(None, None, None)),
        Some("update_fence_unproven")
    );
    assert!(ops.journal(operation).unwrap().attempt.is_none());
    assert_eq!(objects.read().unwrap().1, version);
    let arm = tests::FakeArm::default();
    let owner = format!("{}:{}", aca::OWNER_TAG, original.tenant_id);
    for desired in original.profile.resources() {
        arm.exists(
            &desired.resource,
            aca::Observed {
                owner: desired.app.then(|| owner.clone()),
                config_digest: desired.config_digest.clone(),
                succeeded: true,
                revisions: aca::Revisions::NotApplicable,
                mounts: false,
            },
        );
    }
    let update = || {
        run(&|bound, bodies| {
            assert!(bound.is_none());
            assert_eq!(bodies, change.profile.bodies());
            Ok(Box::new(arm.clone()))
        })
    };
    assert_eq!(update(), Some("reader_enrollment_stale"));
    let journal = ops.journal(operation).unwrap();
    assert_eq!(journal.attempt.as_deref(), Some(attempt));
    assert_eq!(aca::reader_update_dispatched(&journal), during_record);
    assert_eq!(arm.calls(), 0);
    assert!(arm.staged_readers().is_empty());
    assert!(ops.terminal(operation).unwrap().is_none());
    let snapshot = objects.read().unwrap().0;
    assert_eq!(snapshot.record_for(&original.tenant_id), Some(&withdrawn));
    assert!(matches!(
        holds(&snapshot, &ops.load(operation).unwrap().intent),
        Some(Slot::Reserved {
            cancellation_requested: false,
            receipt: None,
            ..
        })
    ));
    if during_record {
        assert_eq!(
            journal.steps.last().unwrap().outcome,
            StepOutcome::Settled {
                observed: "failed:reader_enrollment_stale".into()
            }
        );
        assert_eq!(update(), Some("cloud_action_failed"));
        assert_eq!(ops.journal(operation).unwrap(), journal);
        assert_eq!(arm.calls(), 0);
        assert!(arm.staged_readers().is_empty());
        assert_eq!(
            objects.read().unwrap().0.record_for(&original.tenant_id),
            Some(&withdrawn)
        );
        return;
    }
    assert_eq!(update(), Some("served_endpoint_unproven"));
    assert!(arm.staged_readers().is_empty());
    assert_eq!(
        arm.sent(),
        [aca::Call {
            resource: original.reader.resource.clone(),
            owner,
            verb: aca::Verb::Update {
                config_digest: change.reader.config_digest.clone()
            },
        }]
    );
    assert_eq!(
        objects.read().unwrap().0.record_for(&original.tenant_id),
        Some(&withdrawn)
    );
    assert!(ops.terminal(operation).unwrap().is_none());
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn provision_with_fake(objects: &Objects, ops: &Operations, now: u64) -> Attempt {
    let arm = tests::FakeArm::default();
    let result = work(
        objects,
        ops,
        &tests::full(),
        &|_, _| Ok(Box::new(arm.clone())),
        None,
        "mixed",
        now,
    )
    .unwrap()
    .unwrap();
    assert_eq!(arm.calls(), 1);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};
    use crate::server::{credentials, tenants};
    use aca::{
        Arm, ArmError, BudgetApproval, Call, Demand, Observed, Poll, Qualification, QuotaProof,
        Revision, Revisions, Verb,
    };
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    pub(super) const CONTROL: &str = "control/state.json";
    pub(super) const PREFIX: &str = "tenant-operations";
    pub(super) const NOW: u64 = 1_700_000_000_000;
    const INIT: &str = r#"{"dimension":"from-approved-profile"}"#;

    /// The tenant's owned writer app.
    pub(super) fn writer(name: &str) -> String {
        format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{name}-writer"
        )
    }

    /// The EPIC-008 example's owned writer app, alone, for `name`.
    fn profile(name: &str) -> String {
        profile_for(&writer(name))
    }

    /// The EPIC-008 example's owned writer app, alone, at `app`.
    fn profile_for(app: &str) -> String {
        json!({"resources": [{
            "id": app,
            "ownership": "owned",
            "body": {
                "location": "westus2",
                "properties": {
                    "environmentId": "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env",
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {
                        "containers": [{
                            "name": "vlite",
                            "image": format!("example.azurecr.io/vlite@sha256:{}", "0".repeat(64)),
                            "resources": {"cpu": 0.5, "memory": "1Gi"},
                        }],
                        "scale": {"minReplicas": 1, "maxReplicas": 1},
                    },
                },
            },
        }]})
        .to_string()
    }

    pub(super) enum Begin {
        Refused,
        Unknown,
        /// Accepted with a pollable handle, its effect not yet visible
        /// (see [`FakeArm::complete_last`]).
        Pending,
    }

    #[derive(Default)]
    struct State {
        begins: VecDeque<Begin>,
        calls: Vec<Call>,
        staged_readers: Vec<String>,
        resources: BTreeMap<String, Observed>,
        /// Latency (on the test clock) the next read takes.
        delay: Option<std::time::Duration>,
        /// Models an adapter with no conditional update (as `ArmClient`).
        updates_unproven: bool,
        /// Models an adapter with no create-only primitive (as `ArmClient`).
        creates_unproven: bool,
    }

    /// The effect of a create or in-place update `call`, numbered `n`: a
    /// new revision named by the call, so a proof of this revision can
    /// only be built from a read after it.
    fn effect(call: &Call, n: usize) -> Option<Observed> {
        let (Verb::Put { config_digest } | Verb::Update { config_digest }) = &call.verb else {
            return None;
        };
        Some(Observed {
            owner: Some(call.owner.clone()),
            config_digest: config_digest.clone(),
            succeeded: true,
            revisions: Revisions::Complete(vec![Revision {
                name: format!("rev-{n}"),
                active: true,
                config_digest: config_digest.clone(),
            }]),
            mounts: false,
        })
    }

    /// A scripted ARM port: a create takes effect at once unless scripted.
    #[derive(Clone, Default)]
    pub(super) struct FakeArm(Arc<Mutex<State>>);

    impl FakeArm {
        pub(super) fn script(&self, begin: Begin) {
            self.0.lock().unwrap().begins.push_back(begin);
        }

        pub(super) fn calls(&self) -> usize {
            self.0.lock().unwrap().calls.len()
        }

        /// Every call sent, in order.
        pub(super) fn sent(&self) -> Vec<Call> {
            self.0.lock().unwrap().calls.clone()
        }

        pub(super) fn staged_readers(&self) -> Vec<String> {
            self.0.lock().unwrap().staged_readers.clone()
        }

        /// Models (or, with `false`, stops modelling) an adapter without a
        /// conditional update, as the production one is.
        pub(super) fn refuse_new_updates(&self, refuse: bool) {
            self.0.lock().unwrap().updates_unproven = refuse;
        }

        /// Models (or, with `false`, stops modelling) an adapter without a
        /// create-only primitive, as the production one is.
        pub(super) fn refuse_new_creates(&self, refuse: bool) {
            self.0.lock().unwrap().creates_unproven = refuse;
        }

        /// The last call's pending effect ([`Begin::Pending`]) takes place.
        pub(super) fn complete_last(&self) {
            let mut state = self.0.lock().unwrap();
            let n = state.calls.len();
            let call = state.calls.last().unwrap().clone();
            let observed = effect(&call, n).unwrap();
            state.resources.insert(call.resource, observed);
        }

        /// The next read blocks for `ms` on the test's monotonic clock.
        pub(super) fn delay_next_read(&self, ms: u64) {
            self.delay_next_read_by(std::time::Duration::from_millis(ms));
        }

        /// The next read blocks for `by` on the test's monotonic clock.
        pub(super) fn delay_next_read_by(&self, by: std::time::Duration) {
            self.0.lock().unwrap().delay = Some(by);
        }

        /// A resource that already exists, as ARM reads it.
        pub(super) fn exists(&self, resource: &str, observed: Observed) {
            self.0
                .lock()
                .unwrap()
                .resources
                .insert(resource.to_owned(), observed);
        }
    }

    impl Arm for FakeArm {
        fn stage_reader_secrets<'a>(
            &self,
            app: &str,
            _: &str,
            _: &str,
            _: &[super::super::reader_inputs::SecretFile],
            _: &super::super::reader_inputs::Identity,
            _: &dyn Fn() -> Result<
                Option<super::super::reader_inputs::CredentialEnrollment<'a>>,
                ApiError,
            >,
        ) -> Result<(), ApiError> {
            self.0.lock().unwrap().staged_readers.push(app.to_owned());
            Ok(())
        }

        /// The offline fake models an adapter with a create primitive
        /// unless [`FakeArm::refuse_new_creates`] was called.
        fn dispatches_new_creates(&self) -> bool {
            !self.0.lock().unwrap().creates_unproven
        }

        /// The offline fake models an adapter with a conditional update
        /// unless [`FakeArm::refuse_new_updates`] was called.
        fn dispatches_new_updates(&self) -> bool {
            !self.0.lock().unwrap().updates_unproven
        }

        /// The workers never delete (only cancellation cleanup does, which
        /// no worker runs); the fake declares the capability explicitly.
        fn dispatches_new_deletes(&self) -> bool {
            true
        }

        /// The workers never stop (only retirement and reader removal do,
        /// which no worker runs); the fake declares it explicitly.
        fn dispatches_new_stops(&self) -> bool {
            true
        }

        fn begin(&self, call: &Call) -> Result<String, ArmError> {
            let mut state = self.0.lock().unwrap();
            state.calls.push(call.clone());
            match state.begins.pop_front() {
                Some(Begin::Refused) => Err(ArmError::Refused("QuotaExceeded".into())),
                Some(Begin::Unknown) => Err(ArmError::Unknown),
                Some(Begin::Pending) => Ok(format!("arm-op-{}", state.calls.len())),
                None => {
                    let n = state.calls.len();
                    if let Some(observed) = effect(call, n) {
                        state.resources.insert(call.resource.clone(), observed);
                    } else if matches!(call.verb, Verb::Stop)
                        && let Some(Observed {
                            revisions: Revisions::Complete(revisions),
                            ..
                        }) = state.resources.get_mut(&call.resource)
                    {
                        for revision in revisions {
                            revision.active = false;
                        }
                    }
                    Ok(format!("arm-op-{n}"))
                }
            }
        }

        fn poll(&self, _operation: &str) -> Result<Poll, ArmError> {
            Ok(Poll::Succeeded)
        }

        fn read(&self, resource: &str) -> Result<Option<Observed>, ArmError> {
            let mut state = self.0.lock().unwrap();
            if let Some(by) = state.delay.take() {
                aca::advance_clock_by_for_test(by);
            }
            Ok(state.resources.get(resource).cloned())
        }
    }

    pub(super) fn full() -> Proofs {
        Proofs {
            qualification: Some(Qualification::for_test()),
            quota: Some(QuotaProof::for_test(Demand {
                apps: 10,
                cores_milli: 10_000,
                memory_mib: 100_000,
            })),
            budget: Some(BudgetApproval::for_test()),
            source: None,
        }
    }

    pub(super) struct World {
        directory: tempfile::TempDir,
        pub(super) memory: Arc<Memory>,
        store: tenants::Store,
        pub(super) objects: Objects,
        pub(super) ops: Operations,
    }

    /// A control state with no tenant, beside an empty operation store.
    pub(super) fn world() -> World {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        World {
            directory,
            objects: Objects::new(memory.clone(), CONTROL),
            ops: Operations::new(memory.clone(), PREFIX),
            memory,
            store,
        }
    }

    impl World {
        fn deployments(&self) -> admin::Deployments {
            admin::Deployments::new(self.memory.clone(), CONTROL, PREFIX)
        }

        /// Accepts and reserves a create the way the CLI does.
        pub(super) fn submit(&self, key: &str, name: &str) -> String {
            self.submit_with_resources(key, name, &[writer(name)])
        }

        fn submit_with_resources(&self, key: &str, name: &str, resources: &[String]) -> String {
            self.submit_profile(key, name, resources, profile(name))
        }

        /// Accepts and reserves a create whose one owned app is `app`.
        fn submit_app(&self, key: &str, name: &str, app: &str) -> String {
            self.submit_profile(key, name, &[app.to_owned()], profile_for(app))
        }

        fn submit_profile(
            &self,
            key: &str,
            name: &str,
            resources: &[String],
            profile: String,
        ) -> String {
            // Each tenant's create links its own HA deployment.
            let mut target = archive_target::tests::linked(1);
            target.deployment_id = Some(format!("{name}-ha"));
            let request = json!({
                "idempotency_key": key,
                "request": {
                    "kind": "create",
                    "name": name,
                    "max_vectors": 1000,
                    "writer_profile": sha256_hex(profile.as_bytes()),
                    "initialization": sha256_hex(INIT.as_bytes()),
                    "resources": resources,
                    "secret_versions": ["archive-sas@3"],
                    "archive_target": target,
                },
                "contents": [profile, INIT],
            });
            let submit = admin::Command::Submit {
                kind: Kind::Create,
                tenant: None,
                request: request.to_string().into_bytes(),
            };
            let created = admin::run(&self.deployments(), &self.store, None, submit, NOW).unwrap();
            assert_eq!(created["operation"]["phase"], "reserved");
            created["operation"]["operation_id"]
                .as_str()
                .unwrap()
                .to_owned()
        }

        pub(super) fn work(
            &self,
            proofs: &Proofs,
            arm: &FakeArm,
            operation: Option<&str>,
            attempt: &str,
        ) -> Result<Option<Attempt>, ApiError> {
            let adapter =
                |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                    Ok(Box::new(arm.clone()))
                };
            work(
                &self.objects,
                &self.ops,
                proofs,
                &adapter,
                operation,
                attempt,
                NOW,
            )
        }

        /// One attempt that was selected.
        #[track_caller]
        pub(super) fn attempt(
            &self,
            proofs: &Proofs,
            arm: &FakeArm,
            operation: Option<&str>,
        ) -> Attempt {
            self.work(proofs, arm, operation, "worker-1")
                .unwrap()
                .expect("an operation is selected")
        }

        pub(super) fn journal_object(&self, id: &str) -> Option<Vec<u8>> {
            self.memory
                .raw(&format!("{PREFIX}/operations/{id}/journal.json"))
        }
    }

    #[track_caller]
    pub(super) fn refused(attempt: &Attempt, outcome: Outcome, code: &str) {
        assert_eq!(attempt.outcome, outcome);
        assert_eq!(attempt.error.as_ref().map(|e| e.code), Some(code));
    }

    #[test]
    fn one_invocation_claims_and_provisions_exactly_one_operation() {
        let w = world();
        let mut ids = [
            (w.submit("a", "contoso"), "contoso"),
            (w.submit("b", "fabrikam"), "fabrikam"),
        ];
        ids.sort();
        let [(first, name), (second, _)] = &ids;
        let control = w.memory.raw(CONTROL).unwrap();
        let arm = FakeArm::default();
        let done = w.attempt(&full(), &arm, None);
        assert_eq!(
            (done.outcome, done.error.is_none()),
            (Outcome::Provisioned, true)
        );
        // The lowest ID, and only that one, is claimed and provisioned.
        assert_eq!(&done.intent.operation_id, first);
        assert!(w.journal_object(second).is_none());
        let journal = w.ops.journal(first).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
        assert_eq!(journal.steps.len(), 1);
        let step = &journal.steps[0];
        assert_eq!(
            (
                step.action.resource.as_str(),
                step.action.operation.as_str()
            ),
            (writer(name).as_str(), "create-app")
        );
        assert_eq!(
            step.outcome,
            StepOutcome::Settled {
                observed: "created".into()
            }
        );
        assert_eq!(arm.calls(), 1);
        // No route: the control state is untouched.
        assert_eq!(w.memory.raw(CONTROL).unwrap(), control);
        let (snapshot, _) = w.objects.read().unwrap();
        assert!(snapshot.record_for(&done.intent.tenant_id).is_none());
        // The next invocation takes the next operation, the one after none.
        let next = w.work(&full(), &arm, None, "worker-2").unwrap().unwrap();
        assert_eq!(
            (next.intent.operation_id.as_str(), next.outcome),
            (second.as_str(), Outcome::Provisioned)
        );
        assert!(w.work(&full(), &arm, None, "worker-3").unwrap().is_none());
        assert_eq!(arm.calls(), 2);
    }

    #[test]
    fn a_refused_dispatch_is_settled_and_reported_failed() {
        let w = world();
        let id = w.submit("a", "contoso");
        let arm = FakeArm::default();
        arm.script(Begin::Refused);
        let done = w.attempt(&full(), &arm, None);
        refused(&done, Outcome::Failed, "cloud_action_failed");
        assert!(
            done.error
                .unwrap()
                .message
                .ends_with("stays claimed by attempt worker-1 until it is proven stopped")
        );
        let journal = w.ops.journal(&id).unwrap();
        assert_eq!(
            journal.steps[0].outcome,
            StepOutcome::Settled {
                observed: "failed:QuotaExceeded".into()
            }
        );
        assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
        // Failed is not retryable: the claim stands.
        assert!(w.work(&full(), &arm, None, "worker-2").unwrap().is_none());
        assert_eq!(arm.calls(), 1);
    }

    #[test]
    fn an_unknown_dispatch_stays_uncertain_and_is_never_retried() {
        let w = world();
        let id = w.submit("a", "contoso");
        let arm = FakeArm::default();
        arm.script(Begin::Unknown);
        let done = w.attempt(&full(), &arm, None);
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        let journal = w.ops.journal(&id).unwrap();
        assert_eq!(journal.steps.len(), 1);
        assert_eq!(journal.steps[0].outcome, StepOutcome::Uncertain {});
        // A claimed operation is never selected again ...
        assert!(w.work(&full(), &arm, None, "worker-2").unwrap().is_none());
        // ... and naming it is a takeover, refused without the port.
        let again = w
            .work(&full(), &arm, Some(&id), "worker-2")
            .unwrap()
            .unwrap();
        refused(&again, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(arm.calls(), 1);
        assert_eq!(w.ops.journal(&id).unwrap(), journal);
    }

    #[test]
    fn a_lost_claim_race_is_refused_before_the_port() {
        let w = world();
        let id = w.submit("a", "contoso");
        let (memory, other) = (w.memory.clone(), id.clone());
        // Another worker claims between this one's selection and its claim.
        w.memory.hook(Op::Put, "journal.json", move || {
            Operations::new(memory, PREFIX)
                .claim(&other, "worker-other", None)
                .unwrap();
        });
        let arm = FakeArm::default();
        let done = w.attempt(&full(), &arm, None);
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(done.intent.operation_id, id);
        assert_eq!(arm.calls(), 0);
        let journal = w.ops.journal(&id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some("worker-other"));
        assert!(journal.steps.is_empty());
    }

    #[test]
    fn a_foreign_claim_is_never_taken_over() {
        let w = world();
        let id = w.submit("a", "contoso");
        w.ops.claim(&id, "worker-stale", None).unwrap();
        let arm = FakeArm::default();
        assert!(w.work(&full(), &arm, None, "worker-1").unwrap().is_none());
        let done = w.attempt(&full(), &arm, Some(&id));
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        assert!(
            done.error.unwrap().message.contains("worker-stale"),
            "the holder is named"
        );
        // The claim is named before a gate that would otherwise refuse.
        let done = w.attempt(&Proofs::default(), &arm, Some(&id));
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(arm.calls(), 0);
        assert_eq!(
            w.ops.journal(&id).unwrap().attempt.as_deref(),
            Some("worker-stale")
        );
    }

    #[test]
    fn nothing_to_claim_is_idle() {
        let w = world();
        let arm = FakeArm::default();
        assert!(w.work(&full(), &arm, None, "worker-1").unwrap().is_none());
        assert!(
            w.work(&Proofs::default(), &arm, None, "worker-1")
                .unwrap()
                .is_none()
        );
        assert_eq!(arm.calls(), 0);
    }

    #[test]
    fn every_gate_refuses_in_order_before_the_claim_and_the_adapter() {
        let w = world();
        let id = w.submit("a", "contoso");
        let built = Cell::new(0);
        let arm = FakeArm::default();
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                built.set(built.get() + 1);
                Ok(Box::new(arm.clone()))
            };
        let full = full();
        let quota = || {
            Some(QuotaProof::for_test(Demand {
                apps: 10,
                cores_milli: 10_000,
                memory_mib: 100_000,
            }))
        };
        let small = Some(QuotaProof::for_test(Demand {
            apps: 1,
            cores_milli: 1,
            memory_mib: 1,
        }));
        let cases = [
            (Proofs::default(), "qualification_missing"),
            (
                Proofs {
                    quota: quota(),
                    budget: Some(BudgetApproval::for_test()),
                    ..Proofs::default()
                },
                "qualification_missing",
            ),
            (
                Proofs {
                    qualification: Some(Qualification::for_test()),
                    budget: Some(BudgetApproval::for_test()),
                    ..Proofs::default()
                },
                "quota_unproven",
            ),
            (
                Proofs {
                    qualification: Some(Qualification::for_test()),
                    quota: small,
                    budget: Some(BudgetApproval::for_test()),
                    source: None,
                },
                "quota_exceeded",
            ),
            (
                Proofs {
                    qualification: Some(Qualification::for_test()),
                    quota: quota(),
                    ..Proofs::default()
                },
                "budget_unapproved",
            ),
        ];
        for (proofs, code) in cases {
            let done = work(&w.objects, &w.ops, &proofs, &adapter, None, "worker-1", NOW)
                .unwrap()
                .unwrap();
            refused(&done, Outcome::Blocked, code);
            assert_eq!(done.intent.operation_id, id);
        }
        assert_eq!((built.get(), arm.calls()), (0, 0));
        assert!(w.journal_object(&id).is_none());
        // With every proof and an adapter, the same operation proceeds.
        let done = work(&w.objects, &w.ops, &full, &adapter, None, "worker-1", NOW)
            .unwrap()
            .unwrap();
        assert_eq!(done.outcome, Outcome::Provisioned);
        assert_eq!((built.get(), arm.calls()), (1, 1));
    }

    #[test]
    fn the_create_time_archive_binding_gates_the_writer_before_any_proof() {
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = w.ops.load(&id).unwrap().intent.tenant_id;
        let name = format!("{PREFIX}/archive-targets/{tenant}/g1.json");
        let bound = w.memory.raw(&name).unwrap();
        let arm = FakeArm::default();
        let built = Cell::new(0);
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                built.set(built.get() + 1);
                Ok(Box::new(arm.clone()))
            };
        let mut tampered: Value = serde_json::from_slice(&bound).unwrap();
        tampered["target"]["account"] = json!("otherarchive");
        let mut newer: Value = serde_json::from_slice(&bound).unwrap();
        newer["target"]["generation"] = json!(2);
        let stale = format!("{PREFIX}/archive-targets/{tenant}/g2.json");
        let cases: [(Option<Value>, Option<Value>, &str); 3] = [
            (None, None, "archive_target_unbound"),
            (Some(tampered), None, "archive_target_mismatch"),
            (None, Some(newer), "archive_target_stale"),
        ];
        for (replaced, planted, code) in cases {
            w.memory.delete(&name).unwrap();
            if let Some(value) = replaced {
                let bytes = serde_json::to_vec(&value).unwrap();
                w.memory.put(&name, &bytes, Cond::Create).unwrap();
            }
            if let Some(value) = planted {
                w.memory.put(&name, &bound, Cond::Create).unwrap();
                let bytes = serde_json::to_vec(&value).unwrap();
                w.memory.put(&stale, &bytes, Cond::Create).unwrap();
            }
            // Even with every proof and an adapter: no adapter, claim or
            // journal before the binding verifies.
            let done = work(&w.objects, &w.ops, &full(), &adapter, None, "worker-1", NOW)
                .unwrap()
                .unwrap();
            refused(&done, Outcome::Blocked, code);
            let _ = w.memory.delete(&stale);
        }
        assert_eq!((built.get(), arm.calls()), (0, 0));
        assert!(w.journal_object(&id).is_none());
        // The exact record restored, the same create proceeds.
        let _ = w.memory.delete(&name);
        w.memory.put(&name, &bound, Cond::Create).unwrap();
        let done = work(&w.objects, &w.ops, &full(), &adapter, None, "worker-1", NOW)
            .unwrap()
            .unwrap();
        assert_eq!(done.outcome, Outcome::Provisioned);
    }

    #[test]
    fn the_create_time_deployment_link_gates_the_writer_before_any_proof() {
        let w = world();
        let id = w.submit("a", "contoso");
        let name = format!("{PREFIX}/deployment-links/contoso-ha.json");
        let linked = w.memory.raw(&name).unwrap();
        let arm = FakeArm::default();
        let built = Cell::new(0);
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                built.set(built.get() + 1);
                Ok(Box::new(arm.clone()))
            };
        let mut rebound: Value = serde_json::from_slice(&linked).unwrap();
        rebound["operation_id"] = json!("0".repeat(32));
        let rebound = serde_json::to_vec(&rebound).unwrap();
        for (stored, code) in [
            (None, "deployment_link_unbound"),
            (Some(&rebound), "deployment_link_mismatch"),
        ] {
            w.memory.delete(&name).unwrap();
            if let Some(bytes) = stored {
                w.memory.put(&name, bytes, Cond::Create).unwrap();
            }
            let done = work(&w.objects, &w.ops, &full(), &adapter, None, "worker-1", NOW)
                .unwrap()
                .unwrap();
            refused(&done, Outcome::Blocked, code);
        }
        assert_eq!((built.get(), arm.calls()), (0, 0));
        assert!(w.journal_object(&id).is_none());
        w.memory.delete(&name).unwrap();
        w.memory.put(&name, &linked, Cond::Create).unwrap();
        let done = work(&w.objects, &w.ops, &full(), &adapter, None, "worker-1", NOW)
            .unwrap()
            .unwrap();
        assert_eq!(done.outcome, Outcome::Provisioned);
    }

    #[test]
    fn a_writer_profile_cannot_change_the_accepted_resource_inventory() {
        let w = world();
        let before = w.memory.raw(CONTROL).unwrap();
        for (name, resources) in [
            ("contoso", vec![writer("other")]),
            ("fabrikam", vec![writer("fabrikam"), writer("extra")]),
            (
                "adatum",
                vec![writer("adatum"), writer("adatum").to_ascii_uppercase()],
            ),
        ] {
            let profile = profile(name);
            let payload = Payload::Create {
                name: name.into(),
                max_vectors: Some(1000),
                writer_profile: sha256_hex(profile.as_bytes()),
                initialization: sha256_hex(INIT.as_bytes()),
                resources,
                secret_versions: vec!["archive-sas@3".into()],
                archive_target: None,
            };
            let error = w
                .ops
                .accept(
                    "admin",
                    name,
                    &payload,
                    &[profile.into_bytes(), INIT.as_bytes().to_vec()],
                    NOW,
                )
                .unwrap_err();
            assert_eq!(error.code, "profile_resource_mismatch");
            assert_eq!(w.memory.raw(CONTROL).unwrap(), before);
        }
    }

    #[test]
    fn a_legacy_mismatched_inventory_is_still_blocked_before_dispatch() {
        let w = world();
        let id = w.submit("legacy", "contoso");
        let mut intent = w.ops.load(&id).unwrap().intent;
        if let Payload::Create { resources, .. } = &mut intent.payload {
            *resources = vec![writer("other")];
        } else {
            panic!("expected create");
        }
        let path = format!("{PREFIX}/operations/{id}/intent.json");
        w.memory
            .set_raw(&path, &serde_json::to_vec(&intent).unwrap());
        let before = w.memory.raw(CONTROL).unwrap();
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                panic!("a mismatched profile must be refused before the ARM adapter")
            };
        let result = work(
            &w.objects,
            &w.ops,
            &full(),
            &adapter,
            Some(&id),
            "worker-1",
            NOW,
        )
        .unwrap()
        .unwrap();
        refused(&result, Outcome::Blocked, "profile_resource_mismatch");
        assert!(w.journal_object(&id).is_none());
        assert_eq!(w.memory.raw(CONTROL).unwrap(), before);
    }

    #[test]
    fn writer_inventory_uses_arm_resource_id_case_semantics() {
        let w = world();
        let id = w.submit_with_resources("a", "contoso", &[writer("contoso").to_ascii_uppercase()]);
        let arm = FakeArm::default();
        let result = w.attempt(&full(), &arm, Some(&id));
        assert_eq!(result.outcome, Outcome::Provisioned);
        assert_eq!(arm.calls(), 1);
    }

    /// The worker hands the adapter the operation ID, so it may dispatch the
    /// operation-bound creates, only when every app the profile owns is
    /// named for that operation ([`aca::bound_app_name`]).
    #[test]
    fn only_a_profile_named_for_its_operation_binds_the_adapter() {
        let probe = world();
        // The operation ID is derived from (principal, idempotency key), so
        // a requester can name the apps before submitting.
        let id = probe.submit("a", "contoso");
        let bound = writer("contoso").replace(
            "contoso-writer",
            &aca::bound_app_name(&id, "writer").unwrap(),
        );
        let other = "fedcba9876543210fedcba9876543210";
        let foreign = writer("contoso").replace(
            "contoso-writer",
            &aca::bound_app_name(other, "writer").unwrap(),
        );
        let cases = [
            (probe, None, None),
            (world(), Some(&foreign), None),
            (world(), Some(&bound), Some(id.clone())),
        ];
        for (w, app, expected) in cases {
            if let Some(app) = app {
                assert_eq!(w.submit_app("a", "contoso", app), id);
            }
            let given = std::cell::RefCell::new(Vec::new());
            let arm = FakeArm::default();
            let adapter = |operation: Option<&str>,
                           _: &BTreeMap<String, Value>|
             -> Result<Box<dyn Arm>, ApiError> {
                given.borrow_mut().push(operation.map(str::to_owned));
                Ok(Box::new(arm.clone()))
            };
            work(&w.objects, &w.ops, &full(), &adapter, None, "worker-1", NOW)
                .unwrap()
                .unwrap();
            assert_eq!(given.into_inner(), vec![expected]);
        }
    }

    /// The production adapter is ITEM-020's `ArmClient`. Building it sends
    /// nothing, and without production proofs it is never built.
    #[test]
    fn the_production_adapter_is_built_only_behind_every_gate() {
        let bodies = BTreeMap::from([(writer("contoso"), json!({"location": "westus2"}))]);
        // No production adapter dispatches new creates, even given a
        // (well-formed or not) operation ID: the bound create is not a
        // create-only or ownership fence (see `production_arm`).
        let production = production_arm(None, None, None);
        assert!(!production(None, &bodies).unwrap().dispatches_new_creates());
        let op = "0123456789abcdef0123456789abcdef";
        for given in [op, "", "0123456789ABCDEF0123456789ABCDEF", &op[1..]] {
            assert!(
                !production(Some(given), &bodies)
                    .unwrap()
                    .dispatches_new_creates()
            );
        }
        let bodies = BTreeMap::from([(writer("contoso"), json!({"location": "westus2"}))]);
        assert!(
            production_arm(
                Some("01234567-89ab-cdef-0123-456789abcdef".into()),
                None,
                None
            )(None, &bodies)
            .is_ok()
        );
        let w = world();
        let id = w.submit("a", "contoso");
        let built = Cell::new(0);
        let production = production_arm(None, None, None);
        let counted = |_: Option<&str>, bodies: &BTreeMap<String, Value>| {
            built.set(built.get() + 1);
            production(None, bodies)
        };
        let done = work(
            &w.objects,
            &w.ops,
            &Proofs::default(),
            &counted,
            None,
            "worker-1",
            NOW,
        )
        .unwrap()
        .unwrap();
        refused(&done, Outcome::Blocked, "qualification_missing");
        assert_eq!(built.get(), 0);
        assert!(w.journal_object(&id).is_none());
    }

    /// A production adapter binds creates only to a live isolation proof
    /// whose resource group holds every desired body; an undeclared boundary
    /// stays unbound, and a failed proof or a body outside it refuses.
    #[test]
    fn production_binds_creates_only_inside_a_proven_isolation_boundary() {
        use super::super::aca::isolation::Isolated;
        let op = "0123456789abcdef0123456789abcdef";
        let client = |bodies: &BTreeMap<String, Value>| {
            arm::ArmClient::new(
                bodies.clone(),
                crate::server::cloud_backup::azure::IdentitySource::from_env(),
                None,
            )
            .unwrap()
        };
        let proved = |group: &str| {
            Ok(Some(Isolated {
                resource_group: format!(
                    "/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups/{group}"
                ),
                actuator_object_id: "11111111-1111-1111-1111-111111111111".into(),
                workload_identities: BTreeSet::new(),
                digest: "d".repeat(64),
            }))
        };
        let inside = BTreeMap::from([(writer("contoso"), json!({"location": "westus2"}))]);
        let bound = bind(client(&inside), op, &inside, || proved("RG-1")).unwrap();
        assert!(Arm::dispatches_new_creates(&bound));
        let unbound = bind(client(&inside), op, &inside, || Ok(None)).unwrap();
        assert!(!Arm::dispatches_new_creates(&unbound));
        let code = |result: Result<arm::ArmClient, ApiError>| result.err().unwrap().code;
        let workload = format!(
            "{}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
            proved("rg-1").unwrap().unwrap().resource_group
        );
        let mut app = inside.clone();
        app.get_mut(&writer("contoso")).unwrap()["identity"] = json!({
            "type":"UserAssigned","userAssignedIdentities":{&workload:{}}
        });
        let assigned = || {
            let mut proof = proved("rg-1")?.unwrap();
            proof
                .workload_identities
                .insert(workload.to_ascii_lowercase());
            Ok(Some(proof))
        };
        assert_eq!(
            code(bind(client(&app), op, &app, || proved("rg-1"))),
            "isolation_unproven"
        );
        assert!(
            bind(client(&app), op, &app, assigned)
                .unwrap()
                .dispatches_new_creates()
        );
        app.get_mut(&writer("contoso")).unwrap()["identity"]["userAssignedIdentities"]
            [format!("{workload}-other")] = json!({});
        assert_eq!(
            code(bind(client(&app), op, &app, assigned)),
            "isolation_unproven"
        );
        assert_eq!(
            code(bind(client(&inside), op, &inside, || proved("rg-10"))),
            "isolation_unproven"
        );
        let mut outside = inside.clone();
        outside.insert(
            writer("contoso").replace("rg-1", "rg-2"),
            json!({"location": "westus2"}),
        );
        assert_eq!(
            code(bind(client(&outside), op, &outside, || proved("rg-1"))),
            "isolation_unproven"
        );
        assert_eq!(
            code(bind(client(&inside), op, &inside, || {
                Err(super::super::conflict("isolation_unproven", "denied"))
            })),
            "isolation_unproven"
        );
    }

    /// Forwards the wrapped adapter's capability; any port call panics.
    struct NoPort(Box<dyn Arm>);

    impl Arm for NoPort {
        fn dispatches_new_creates(&self) -> bool {
            self.0.dispatches_new_creates()
        }
        fn dispatches_new_updates(&self) -> bool {
            self.0.dispatches_new_updates()
        }
        fn dispatches_new_deletes(&self) -> bool {
            self.0.dispatches_new_deletes()
        }
        fn dispatches_new_stops(&self) -> bool {
            self.0.dispatches_new_stops()
        }
        fn begin(&self, _: &Call) -> Result<String, ArmError> {
            panic!("no create may be dispatched")
        }
        fn poll(&self, _: &str) -> Result<Poll, ArmError> {
            panic!("nothing may be polled")
        }
        fn read(&self, _: &str) -> Result<Option<Observed>, ArmError> {
            panic!("nothing may be read")
        }
    }

    /// Past every gate, the production adapter's own capability blocks an
    /// unclaimed create before the claim and any port call: the journal and
    /// the reservation stay untouched and the operation stays selectable.
    #[test]
    fn the_production_adapter_blocks_a_new_create_before_the_claim() {
        let w = world();
        let id = w.submit("a", "contoso");
        let control = w.memory.raw(CONTROL).unwrap();
        let built = Cell::new(0);
        let production = production_arm(None, None, None);
        let wrapped =
            |_: Option<&str>, bodies: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                built.set(built.get() + 1);
                Ok(Box::new(NoPort(production(None, bodies)?)))
            };
        for _ in 0..2 {
            let done = work(&w.objects, &w.ops, &full(), &wrapped, None, "worker-1", NOW)
                .unwrap()
                .unwrap();
            refused(&done, Outcome::Blocked, "create_primitive_unproven");
            let message = &done.error.as_ref().unwrap().message;
            assert!(message.ends_with("; nothing was claimed"), "{message}");
            assert_eq!(done.intent.operation_id, id);
            assert!(w.journal_object(&id).is_none());
            assert_eq!(w.memory.raw(CONTROL).unwrap(), control);
        }
        assert_eq!(built.get(), 2);
        // Earlier gates keep their order and codes ahead of it.
        let done = work(
            &w.objects,
            &w.ops,
            &Proofs::default(),
            &wrapped,
            None,
            "worker-1",
            NOW,
        )
        .unwrap()
        .unwrap();
        refused(&done, Outcome::Blocked, "qualification_missing");
        // A claim without a journaled step has nothing to resume: still
        // blocked, unchanged, and reported as no new claim (this attempt's
        // own claim stands); another attempt is still fenced first.
        w.ops.claim(&id, "worker-1", None).unwrap();
        let journal = w.journal_object(&id);
        let done = work(
            &w.objects,
            &w.ops,
            &full(),
            &wrapped,
            Some(&id),
            "worker-1",
            NOW,
        )
        .unwrap()
        .unwrap();
        refused(&done, Outcome::Blocked, "create_primitive_unproven");
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            message.ends_with("; no new claim was made; this attempt's existing claim stands")
                && !message.contains("nothing was claimed"),
            "{message}"
        );
        assert_eq!(w.journal_object(&id), journal);
        assert_eq!(
            w.ops.journal(&id).unwrap().attempt.as_deref(),
            Some("worker-1")
        );
        assert_eq!(built.get(), 3);
        let done = work(
            &w.objects,
            &w.ops,
            &full(),
            &wrapped,
            Some(&id),
            "worker-2",
            NOW,
        )
        .unwrap()
        .unwrap();
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(built.get(), 3);
        assert_eq!(w.memory.raw(CONTROL).unwrap(), control);
    }

    #[test]
    fn production_refuses_through_the_cli_core_before_the_claim() {
        let w = world();
        let id = w.submit("a", "contoso");
        let log = audit::Log::open(w.directory.path()).unwrap();
        let command = |operation: Option<&str>| admin::Command::Work {
            operation: operation.map(str::to_owned),
            attempt: "worker-1".into(),
            client_id: None,
            preflight: None,
        };
        let error =
            admin::run(&w.deployments(), &w.store, Some(&log), command(None), NOW).unwrap_err();
        assert_eq!(error.code, "qualification_missing");
        assert!(
            error.message.ends_with(&format!(
                "; operation {id}, attempt worker-1, outcome blocked"
            )),
            "{}",
            error.message
        );
        let error =
            admin::run(&w.deployments(), &w.store, None, command(Some(&id)), NOW).unwrap_err();
        assert_eq!(error.code, "qualification_missing");
        assert!(w.journal_object(&id).is_none());
        let events = log.tail(10).unwrap();
        let event = events
            .iter()
            .find(|e| e["event"] == "tenant_deployment_attempt")
            .unwrap();
        assert_eq!(event["operation_id"], id.as_str());
        assert_eq!(event["attempt"], "worker-1");
        assert_eq!(event["outcome"], "blocked");
        assert_eq!(event["code"], "qualification_missing");
        let error =
            admin::run(&w.deployments(), &w.store, None, command(Some("0")), NOW).unwrap_err();
        assert_eq!(error.code, "operation_not_found");
        let idle = world();
        let result =
            admin::run(&idle.deployments(), &idle.store, None, command(None), NOW).unwrap();
        assert_eq!(result, json!({"outcome": "idle", "releases_recovered": []}));
    }

    /// The CLI's production proofs come from the locked admin directory's
    /// preflight record: absent, preflight refuses as before; malformed, it
    /// refuses as such. Neither reads usage nor builds an adapter.
    #[test]
    fn the_cli_core_resolves_preflight_from_the_admin_record() {
        let w = world();
        let id = w.submit("a", "contoso");
        let dir = tempfile::tempdir().unwrap();
        let command = || admin::Command::Work {
            operation: Some(id.clone()),
            attempt: "worker-1".into(),
            client_id: None,
            preflight: Some(Arc::new(admin::hold_admin_dir(dir.path(), "").unwrap())),
        };
        let error = admin::run(&w.deployments(), &w.store, None, command(), NOW).unwrap_err();
        assert_eq!(error.code, "qualification_missing");
        let record = dir.path().join(aca::preflight_evidence::RECORD);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(&record, b"{\"schema\":\"other\"}").unwrap();
        let error = admin::run(&w.deployments(), &w.store, None, command(), NOW).unwrap_err();
        assert_eq!(error.code, "preflight_record_invalid");
        assert!(w.journal_object(&id).is_none());
    }

    #[test]
    fn the_cli_core_reports_a_provisioned_attempt_and_audits_it() {
        let w = world();
        let id = w.submit("a", "contoso");
        let log = audit::Log::open(w.directory.path()).unwrap();
        let arm = FakeArm::default();
        let adapter = |_: Option<&str>,
                       _: &BTreeMap<String, Value>|
         -> Result<Box<dyn Arm>, ApiError> { Ok(Box::new(arm.clone())) };
        let result = admin::work(
            &w.deployments(),
            Some(&log),
            &full(),
            &adapter,
            None,
            "worker-1",
            NOW,
        )
        .unwrap();
        assert_eq!(result["outcome"], "provisioned");
        assert_eq!(result["attempt"], "worker-1");
        assert_eq!(result["audit_recorded"], true);
        assert_eq!(result["operation"]["operation_id"], id.as_str());
        assert_eq!(result["operation"]["phase"], "reserved");
        let events = log.tail(10).unwrap();
        let event = events
            .iter()
            .find(|e| e["event"] == "tenant_deployment_attempt")
            .unwrap();
        assert_eq!(event["outcome"], "provisioned");
        assert!(event.get("code").is_none());
        // An unknown outcome is an error, never success.
        let w = world();
        w.submit("a", "fabrikam");
        arm.script(Begin::Unknown);
        let error = admin::work(
            &w.deployments(),
            None,
            &full(),
            &adapter,
            None,
            "worker-1",
            NOW,
        )
        .unwrap_err();
        assert_eq!(error.code, "cloud_outcome_unknown");
        assert!(
            error
                .message
                .contains("stays claimed by attempt worker-1 until it is proven stopped")
                && error.message.ends_with("outcome unknown"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_cancelled_operation_is_not_selected_or_provisioned() {
        let w = world();
        let id = w.submit("a", "contoso");
        let status = admin::run(
            &w.deployments(),
            &w.store,
            None,
            admin::Command::Status {
                operation: id.clone(),
            },
            NOW,
        )
        .unwrap();
        let operation = &status["operation"];
        let cancel = admin::Command::Act {
            operation: id.clone(),
            verb: "cancel".into(),
            request: json!({
                "idempotency_key": "c",
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
            })
            .to_string()
            .into_bytes(),
        };
        admin::run(&w.deployments(), &w.store, None, cancel, NOW).unwrap();
        let arm = FakeArm::default();
        assert!(w.work(&full(), &arm, None, "worker-1").unwrap().is_none());
        let done = w.attempt(&full(), &arm, Some(&id));
        refused(&done, Outcome::Blocked, "operation_not_provisionable");
        assert_eq!(arm.calls(), 0);
    }

    #[test]
    fn store_faults_and_unknown_ids_fail_closed_without_a_claim() {
        let w = world();
        let id = w.submit("a", "contoso");
        let arm = FakeArm::default();
        w.memory.fault(Op::Get, "journal.json", Fault::Refuse, 0, 1);
        let error = w.work(&full(), &arm, None, "worker-1").err().unwrap();
        assert_eq!(error.code, "operation_store_unavailable");
        w.memory.fault(Op::Get, "intent.json", Fault::Refuse, 0, 1);
        let error = w.work(&full(), &arm, None, "worker-1").err().unwrap();
        assert_eq!(error.code, "operation_store_unavailable");
        w.memory.fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
        let error = w.work(&full(), &arm, None, "worker-1").err().unwrap();
        assert_eq!(error.code, "control_state_unavailable");
        for bad in ["0", "../x", &id.to_uppercase(), &"0".repeat(32)] {
            let error = w.work(&full(), &arm, Some(bad), "worker-1").err().unwrap();
            assert_eq!(error.code, "operation_not_found", "{bad}");
        }
        assert!(w.journal_object(&id).is_none());
        assert_eq!(arm.calls(), 0);
    }

    // ------------------------------------------ ITEM-024: release sweep

    fn cli_work() -> admin::Command {
        admin::Command::Work {
            operation: None,
            attempt: "worker-1".into(),
            client_id: None,
            preflight: None,
        }
    }

    /// Cancels `id` through the CLI with its current tokens.
    fn cancel(w: &World, id: &str, key: &str) -> Result<Value, ApiError> {
        let status = admin::Command::Status {
            operation: id.to_owned(),
        };
        let status = admin::run(&w.deployments(), &w.store, None, status, NOW).unwrap();
        let operation = &status["operation"];
        let cancel = admin::Command::Act {
            operation: id.to_owned(),
            verb: "cancel".into(),
            request: json!({
                "idempotency_key": key,
                "expected_operation_generation": operation["operation_generation"],
                "expected_lifecycle_generation": operation["lifecycle_generation"],
            })
            .to_string()
            .into_bytes(),
        };
        admin::run(&w.deployments(), &w.store, None, cancel, NOW)
    }

    /// Cancels `id`, sealing it, but the release after the seal is refused:
    /// the reservation stays held with the cancellation requested.
    fn lose_release(w: &World, id: &str) -> String {
        w.memory.fault(Op::Put, CONTROL, Fault::Refuse, 1, 1);
        assert!(cancel(w, id, "lost").is_err());
        let intent = w.ops.load(id).unwrap().intent;
        assert!(matches!(
            w.ops.terminal(id).unwrap(),
            Some(Terminal {
                outcome: TerminalOutcome::Cancelled,
                ..
            })
        ));
        assert!(matches!(
            slot(w, &intent.tenant_id).slot,
            Slot::Reserved { cancellation_requested: true, receipt: None, ref operation_id, .. }
                if *operation_id == id
        ));
        intent.tenant_id
    }

    fn slot(w: &World, tenant: &str) -> crate::server::control_state::Lifecycle {
        w.objects
            .read()
            .unwrap()
            .0
            .lifecycle(tenant)
            .unwrap()
            .clone()
    }

    fn terminal_object(w: &World, id: &str) -> Vec<u8> {
        w.memory
            .raw(&format!("{PREFIX}/operations/{id}/terminal.json"))
            .unwrap()
    }

    #[track_caller]
    fn released_by(w: &World, tenant: &str, id: &str) {
        let terminal = sha256_hex(&terminal_object(w, id));
        assert!(
            matches!(
                &slot(w, tenant).slot,
                Slot::Released { operation_id, terminal_digest }
                    if operation_id == id && *terminal_digest == terminal
            ),
            "{:?}",
            slot(w, tenant)
        );
    }

    #[test]
    fn the_worker_releases_a_sealed_cancellation_whose_release_failed() {
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        let generation = slot(&w, &tenant).generation;
        let terminal = terminal_object(&w, &id);
        let log = audit::Log::open(w.directory.path()).unwrap();
        // Each `run` opens fresh stores, as a restarted worker does.
        let result = admin::run(&w.deployments(), &w.store, Some(&log), cli_work(), NOW).unwrap();
        assert_eq!(
            result,
            json!({
                "outcome": "idle",
                "releases_recovered": [{"operation_id": id, "audit_recorded": true}],
            })
        );
        released_by(&w, &tenant, &id);
        // The seal, its operation and the lifecycle generation are kept.
        assert_eq!(terminal_object(&w, &id), terminal);
        assert_eq!(slot(&w, &tenant).generation, generation);
        let events = log.tail(10).unwrap();
        let event = events
            .iter()
            .find(|e| e["event"] == "tenant_deployment_release_recovered")
            .unwrap();
        assert_eq!(event["operation_id"], id.as_str());
        assert_eq!(event["tenant_id"], tenant.as_str());
        assert_eq!(event["attempt"], "worker-1");
        // Repeated: nothing is left to release, and nothing is written.
        let control = w.memory.raw(CONTROL).unwrap();
        let again = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap();
        assert_eq!(again, json!({"outcome": "idle", "releases_recovered": []}));
        assert_eq!(w.memory.raw(CONTROL).unwrap(), control);
        // Released: a fresh cancel is ended, and the status says so.
        assert_eq!(
            cancel(&w, &id, "late").unwrap_err().code,
            "operation_terminal"
        );
        let status = admin::Command::Status {
            operation: id.clone(),
        };
        let status = admin::run(&w.deployments(), &w.store, None, status, NOW).unwrap();
        assert_eq!(status["operation"]["phase"], "cancelled");
        assert_eq!(status["operation"]["observed"]["reserved"], false);
        assert_eq!(status["operation"]["observed"]["release_pending"], false);
    }

    #[test]
    fn an_unknown_release_write_is_resolved_by_readback_never_masked() {
        // Applied, then an unknown result: the readback confirms it.
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
        let result = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap();
        assert_eq!(result["releases_recovered"][0]["operation_id"], id.as_str());
        released_by(&w, &tenant, &id);

        // Not applied, unknown result: an error naming the operation; the
        // slot stays held, nothing is attempted, and a later run finishes.
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        let other = w.submit("b", "fabrikam");
        w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
        let error = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap_err();
        assert_eq!(error.code, "operation_indeterminate");
        assert!(
            error.message.ends_with(&format!(
                "; the release of sealed cancellation {id} is unconfirmed; no operation was attempted"
            )),
            "{}",
            error.message
        );
        assert!(matches!(
            slot(&w, &tenant).slot,
            Slot::Reserved {
                cancellation_requested: true,
                ..
            }
        ));
        assert!(w.journal_object(&other).is_none());
        let result = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap_err();
        // Released this time; then the production gates refuse `other`.
        assert_eq!(result.code, "qualification_missing");
        assert!(
            result.message.contains(&format!(
                "operation {other}, attempt worker-1, outcome blocked"
            )),
            "{}",
            result.message
        );
        assert!(
            result
                .message
                .contains(&format!("\"operation_id\":\"{id}\"")),
            "{}",
            result.message
        );
        assert!(
            result.message.contains("\"audit_recorded\":false"),
            "{}",
            result.message
        );
        released_by(&w, &tenant, &id);
    }

    #[test]
    fn a_partial_sweep_failure_reports_the_previously_recovered_operation() {
        let w = world();
        let first = w.submit("a", "contoso");
        let first_tenant = lose_release(&w, &first);
        let second = w.submit("b", "fabrikam");
        let second_tenant = lose_release(&w, &second);
        let (snapshot, _) = w.objects.read().unwrap();
        let ids: Vec<_> = snapshot
            .lifecycles()
            .iter()
            .filter_map(|entry| match &entry.slot {
                Slot::Reserved { operation_id, .. } => Some(operation_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 2);
        w.memory.fault(Op::Put, CONTROL, Fault::Refuse, 1, 1);
        let error = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap_err();
        assert!(
            error
                .message
                .contains(&format!("\"operation_id\":\"{}\"", ids[0])),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("\"audit_recorded\":false"),
            "{}",
            error.message
        );
        assert!(error.message.contains(&ids[1]), "{}", error.message);
        assert!(
            error.message.ends_with("; no operation was attempted"),
            "{}",
            error.message
        );
        if ids[0] == first {
            released_by(&w, &first_tenant, &first);
        } else {
            released_by(&w, &second_tenant, &second);
        }
    }

    #[test]
    fn a_release_another_writer_won_is_not_redone_or_masked() {
        // Another releaser wins between the read and the write: the CAS
        // loses, and the readback confirms the release it wanted.
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        let intent = w.ops.load(&id).unwrap().intent;
        let memory = w.memory.clone();
        let raced = intent.clone();
        w.memory.hook(Op::Put, CONTROL, move || {
            let objects = Objects::new(memory.clone(), CONTROL);
            Operations::new(memory, PREFIX)
                .release(&objects, &raced, NOW)
                .unwrap();
        });
        let result = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap();
        assert_eq!(result["outcome"], "idle");
        released_by(&w, &tenant, &id);

        // ... and the tenant is reserved again by another operation before
        // the sweep writes: that reservation is never released.
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        let intent = w.ops.load(&id).unwrap().intent;
        let other = "b".repeat(32);
        let memory = w.memory.clone();
        let (raced, next) = (intent.clone(), other.clone());
        w.memory.hook(Op::Put, CONTROL, move || {
            let objects = Objects::new(memory.clone(), CONTROL);
            Operations::new(memory, PREFIX)
                .release(&objects, &raced, NOW)
                .unwrap();
            objects
                .update(NOW, |current| {
                    current.reserve(&raced.tenant_id, &next, Kind::Create, &"c".repeat(64))
                })
                .unwrap();
        });
        let generation = slot(&w, &tenant).generation;
        let result = admin::run(&w.deployments(), &w.store, None, cli_work(), NOW).unwrap();
        assert_eq!(result, json!({"outcome": "idle", "releases_recovered": []}));
        let entry = slot(&w, &tenant);
        assert_eq!(entry.generation, generation + 1);
        assert!(matches!(
            entry.slot,
            Slot::Reserved { ref operation_id, cancellation_requested: false, receipt: None, .. }
                if *operation_id == other
        ));
    }

    #[test]
    fn the_sweep_releases_only_sealed_cancellations_then_the_worker_runs() {
        let w = world();
        let lost = w.submit("a", "contoso");
        let lost_tenant = lose_release(&w, &lost);
        // Cancellation requested but not sealed: not the sweep's to end.
        let unsealed = w.submit("b", "fabrikam");
        let unsealed_intent = w.ops.load(&unsealed).unwrap().intent;
        request_cancel(&w.ops, &w.objects, &unsealed_intent, NOW).unwrap();
        let unsealed_slot = slot(&w, &unsealed_intent.tenant_id);
        // Uncancelled: provisioned by the same invocation, after the sweep.
        let live = w.submit("c", "northwind");
        let live_tenant = w.ops.load(&live).unwrap().intent.tenant_id;
        let arm = FakeArm::default();
        let adapter = |_: Option<&str>,
                       _: &BTreeMap<String, Value>|
         -> Result<Box<dyn Arm>, ApiError> { Ok(Box::new(arm.clone())) };
        let result = admin::work(
            &w.deployments(),
            None,
            &full(),
            &adapter,
            None,
            "worker-1",
            NOW,
        )
        .unwrap();
        assert_eq!(result["outcome"], "provisioned");
        assert_eq!(result["operation_id"], live.as_str());
        assert_eq!(
            result["releases_recovered"],
            json!([{"operation_id": lost, "audit_recorded": false}])
        );
        released_by(&w, &lost_tenant, &lost);
        assert_eq!(slot(&w, &unsealed_intent.tenant_id), unsealed_slot);
        assert!(w.ops.terminal(&unsealed).unwrap().is_none());
        assert!(matches!(
            slot(&w, &live_tenant).slot,
            Slot::Reserved {
                cancellation_requested: false,
                receipt: None,
                ..
            }
        ));
    }

    #[test]
    fn an_unreadable_sealed_record_fails_the_sweep_closed() {
        let w = world();
        let id = w.submit("a", "contoso");
        let tenant = lose_release(&w, &id);
        let other = w.submit("b", "fabrikam");
        let arm = FakeArm::default();
        let adapter = |_: Option<&str>,
                       _: &BTreeMap<String, Value>|
         -> Result<Box<dyn Arm>, ApiError> { Ok(Box::new(arm.clone())) };
        let work = || {
            admin::work(
                &w.deployments(),
                None,
                &full(),
                &adapter,
                None,
                "worker-1",
                NOW,
            )
        };
        w.memory
            .fault(Op::Get, "terminal.json", Fault::Refuse, 0, 1);
        let error = work().unwrap_err();
        assert_eq!(error.code, "operation_store_unavailable");
        assert!(error.message.contains(&id), "{}", error.message);
        assert!(
            error.message.ends_with("; no operation was attempted"),
            "{}",
            error.message
        );
        let name = format!("{PREFIX}/operations/{id}/terminal.json");
        let sealed = w.memory.raw(&name).unwrap();
        w.memory.set_raw(&name, b"{");
        assert!(work().is_err());
        assert!(matches!(
            slot(&w, &tenant).slot,
            Slot::Reserved {
                cancellation_requested: true,
                ..
            }
        ));
        assert!(w.journal_object(&other).is_none());
        assert_eq!(arm.calls(), 0);
        // Restored: the next run releases it and then provisions `other`.
        w.memory.set_raw(&name, &sealed);
        let result = work().unwrap();
        assert_eq!(result["operation_id"], other.as_str());
        released_by(&w, &tenant, &id);
    }

    #[test]
    fn attempt_ids_are_fresh_and_bounded() {
        let none = |_: &str| None;
        let (a, b) = (
            attempt_id_from(None, none).unwrap(),
            attempt_id_from(None, none).unwrap(),
        );
        assert_ne!(a, b);
        assert!(a.starts_with("worker-") && is_hex(&a["worker-".len()..], 32));
    }

    /// `--aca-job` is an exact ACA Job resource ID; its name is returned.
    #[test]
    fn aca_job_ids_parse_only_the_exact_job_grammar() {
        let name = "a".repeat(32);
        let longest = format!(
            "/subscriptions/{}/resourceGroups/{}/providers/Microsoft.App/jobs/{name}",
            "s".repeat(64),
            "r".repeat(90)
        );
        for (id, job) in [
            (
                "/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/jobs/test-worker",
                "test-worker",
            ),
            (
                "/subscriptions/00000000-0000-4000-8000-000000000001/resourceGroups/RG_1.a/providers/Microsoft.App/jobs/w0b",
                "w0b",
            ),
            (longest.as_str(), name.as_str()),
        ] {
            assert_eq!(aca_job_name(id), Some(job), "{id}");
        }
        let base = "/subscriptions/s/resourceGroups/rg/providers/Microsoft.App/jobs/";
        let too_long_sub = format!(
            "/subscriptions/{}/resourceGroups/rg/providers/Microsoft.App/jobs/test-worker",
            "s".repeat(65)
        );
        let too_long_rg = format!(
            "/subscriptions/s/resourceGroups/{}/providers/Microsoft.App/jobs/test-worker",
            "r".repeat(91)
        );
        let too_long_job = format!("{base}{}", "a".repeat(33));
        for id in [
            "",
            "test-worker",
            &format!("{base}test-worker/"),
            &format!("{base}test-worker/executions/test-worker-abc12"),
            &format!("{base}Test-Worker"),
            &format!("{base}test--worker"),
            &format!("{base}test-worker-"),
            &format!("{base}9worker"),
            &format!("{base}ab"),
            &format!("{base}test-worker\n"),
            &too_long_job,
            &too_long_sub,
            &too_long_rg,
            "/subscriptions/s/resourceGroups/rg/providers/Microsoft.App/containerApps/test-worker",
            "/subscriptions/s/resourceGroups/rg/providers/microsoft.app/jobs/test-worker",
            "/subscriptions/s/resourcegroups/rg/providers/Microsoft.App/jobs/test-worker",
            "/subscriptions//resourceGroups/rg/providers/Microsoft.App/jobs/test-worker",
            "/subscriptions/s/resourceGroups/rg./providers/Microsoft.App/jobs/test-worker",
            "/subscriptions/-s/resourceGroups/rg/providers/Microsoft.App/jobs/test-worker",
            "/subscriptions/s s/resourceGroups/rg/providers/Microsoft.App/jobs/test-worker",
            "subscriptions/s/resourceGroups/rg/providers/Microsoft.App/jobs/test-worker",
        ] {
            assert_eq!(aca_job_name(id), None, "{id:?}");
        }
    }

    /// The label needs the configured job: with none, or with an injected
    /// job name that is not the configured one, the ID stays unlabelled
    /// even for a well-formed execution.
    #[test]
    fn attempt_ids_label_only_executions_of_the_configured_job() {
        let env = |name: &str| match name {
            "CONTAINER_APP_JOB_NAME" => Some("vlite-worker".to_owned()),
            "CONTAINER_APP_JOB_EXECUTION_NAME" => Some("vlite-worker-abc12".to_owned()),
            _ => None,
        };
        for job in [
            None,
            Some("other-worker"),
            Some("vlite-worke"),
            Some("vlite-worker-abc12"),
        ] {
            let id = attempt_id_from(job, env).unwrap();
            assert!(!id.contains('@'), "{job:?}: {id}");
        }
        assert!(
            attempt_id_from(Some("vlite-worker"), env)
                .unwrap()
                .ends_with("@aca-execution:vlite-worker-abc12")
        );
        // The configured job and the execution agree, the injected job name
        // does not.
        let other = |name: &str| match name {
            "CONTAINER_APP_JOB_NAME" => Some("other-worker".to_owned()),
            "CONTAINER_APP_JOB_EXECUTION_NAME" => Some("vlite-worker-abc12".to_owned()),
            _ => None,
        };
        let id = attempt_id_from(Some("vlite-worker"), other).unwrap();
        assert!(!id.contains('@'), "{id}");
    }

    /// The ACA execution label is appended only for a well-formed
    /// `<job>-<suffix>` pair; it stays within the claim's 128-character
    /// bound, and every other shape yields the plain random ID.
    #[test]
    fn attempt_ids_label_only_well_formed_aca_executions() {
        let env = |job: &'static str, execution: &'static str| {
            move |name: &str| match name {
                "CONTAINER_APP_JOB_NAME" => Some(job.to_owned()),
                "CONTAINER_APP_JOB_EXECUTION_NAME" => Some(execution.to_owned()),
                _ => None,
            }
        };
        let labelled = attempt_id_from(
            Some("vlite-worker"),
            env("vlite-worker", "vlite-worker-abc12"),
        )
        .unwrap();
        let (random, label) = labelled.split_once('@').unwrap();
        assert!(random.starts_with("worker-") && is_hex(&random["worker-".len()..], 32));
        assert_eq!(label, "aca-execution:vlite-worker-abc12");
        let (job, suffix) = ("a".repeat(32), "0".repeat(32));
        let longest = format!("{job}-{suffix}");
        let lookup = |name: &str| match name {
            "CONTAINER_APP_JOB_NAME" => Some(job.clone()),
            "CONTAINER_APP_JOB_EXECUTION_NAME" => Some(longest.clone()),
            _ => None,
        };
        let id = attempt_id_from(Some(&job), lookup).unwrap();
        assert!(id.ends_with(&longest) && id.len() <= 128, "{}", id.len());
        for (job, execution) in [
            ("vlite-worker", "other-job-abc12"),
            ("vlite-worker", "vlite-worker"),
            ("vlite-worker", "vlite-worker-"),
            ("vlite-worker", "vlite-worker-ABC12"),
            ("vlite-worker", "vlite-worker-ab-12"),
            ("vlite-worker", "vlite-worker-a\nb"),
            ("Bad_Name", "Bad_Name-abc12"),
            ("9job", "9job-abc12"),
            ("", "-abc12"),
        ] {
            let id = attempt_id_from(Some(job), env(job, execution)).unwrap();
            assert!(!id.contains('@'), "{job:?} {execution:?}: {id}");
        }
        let half = |name: &str| (name == "CONTAINER_APP_JOB_NAME").then(|| "vlite-worker".into());
        assert!(
            !attempt_id_from(Some("vlite-worker"), half)
                .unwrap()
                .contains('@')
        );
    }

    /// A labelled attempt is still just an attempt: a different labelled
    /// attempt, even naming the same execution, is refused takeover.
    #[test]
    fn labelled_attempts_never_prove_a_holder_stopped() {
        let w = world();
        let id = w.submit("a", "contoso");
        let env = |name: &str| match name {
            "CONTAINER_APP_JOB_NAME" => Some("vlite-worker".to_owned()),
            "CONTAINER_APP_JOB_EXECUTION_NAME" => Some("vlite-worker-abc12".to_owned()),
            _ => None,
        };
        let job = Some("vlite-worker");
        let (holder, next) = (
            attempt_id_from(job, env).unwrap(),
            attempt_id_from(job, env).unwrap(),
        );
        w.ops.claim(&id, &holder, None).unwrap();
        let arm = FakeArm::default();
        let done = w.work(&full(), &arm, Some(&id), &next).unwrap().unwrap();
        assert_eq!(done.outcome, Outcome::Blocked);
        let error = done.error.unwrap();
        assert_eq!(error.code, "actuator_fence_unproven");
        assert!(error.message.contains(&holder));
        assert_eq!(w.ops.journal(&id).unwrap().attempt, Some(holder));
        assert_eq!(arm.calls(), 0);
    }
}
