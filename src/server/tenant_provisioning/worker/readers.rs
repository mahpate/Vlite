//! design-tenant-provisioning EPIC-009 ITEM-022 x EPIC-005 ITEM-012: the
//! worker's gate-first composition of one accepted, present `set_readers`
//! change.
//!
//! Every gate refuses before a new claim or cloud mutation. Encrypted
//! staging can read the declared identity from ARM before the claim:
//!
//! 1. the change has not ended, been withdrawn or had a cancellation
//!    requested (`operation_not_provisionable`), and no other attempt
//!    holds it (`actuator_fence_unproven`);
//! 2. only a present fleet is run here (`profile_unsupported`);
//! 3. the tenant's create-time writer archive binding is reloaded and
//!    verified, with the verified create's own writer apps and the
//!    administrator's stored reader approval of this change's exact pair
//!    at that binding's deployment and generation
//!    ([`archive_target::for_reader`]; a stored approval bound elsewhere
//!    `reader_approval_mismatch`), then the retained reader inputs resolve
//!    ([`reader_inputs::resolve`]) against them (tenant, writer identities
//!    and bound control projection first; no stored approval
//!    `reader_approval_unavailable`): never request fields, template
//!    booleans or a caller's choice;
//! 4. [`aca::preflight`] with the qualification, quota and budget proofs;
//! 5. a pin-scope proof and a fleet observation source are present
//!    (`pin_scope_unproven`, `fleet_observation_unavailable`): the trusted
//!    caller's [`Evidence`], the only inputs the store cannot supply. The
//!    driver needs both before it can seal, so a change without them is
//!    not claimed only to strand it. The source is not called here;
//! 6. [`aca::readers_precheck`]: the anchor and plan checks the
//!    reservation would refuse;
//! 7. [`aca::reader_apps`]: the verified create's writer apps are exactly
//!    the writers the change plans against (`reader_anchor_mismatch`), and
//!    the profile's reader app is the one reader app it plans, never a
//!    writer (`reader_app_mismatch`), ASCII case-insensitively;
//! 8. [`reader_inputs::Materialization::check`]: the tenant reader's
//!    generation binding and this change's intent are absent or exactly
//!    these bytes (`reader_materialization_conflict`, malformed or other
//!    records `reader_materialization_invalid`, unreadable
//!    `operation_store_unavailable`);
//! 9. once the adapter is built, a new encrypted reader requires a verified
//!    identity mapping before credential acquisition. A change
//!    with no journaled step has nothing to recover, only the plan's new
//!    reader action, refused when the adapter cannot make it: a create of
//!    the profile's reader app (none planned) `create_primitive_unproven`
//!    ([`aca::Arm::dispatches_new_creates`]), an in-place update of the
//!    planned one `update_fence_unproven`
//!    ([`aca::Arm::dispatches_new_updates`]). So is one this attempt
//!    already claimed whose every step is
//!    a settled read-only verify of its plan or of a verified profile
//!    resource ([`aca::reader_steps_read_only`]): it still needs that same
//!    new action, and whatever earlier runs recorded, reserved or withdrew
//!    stands. A change with any other journaled step is resumed: its
//!    handles are polled and read back, an uncertain step stays `unknown`,
//!    and the driver refuses a later new action unrecorded and unwithdrawn
//!    (`blocked`, the claim standing).
//!
//! Then the existing reader driver runs once: claim ([`aca::Driver::new`]),
//! [`reader_inputs::Materialization::record`] (create-only, a lost
//! acknowledgement reconciled by exact readback, an unconfirmed write
//! `operation_indeterminate`; an intent, never proof of any secret's
//! contents or materialization),
//! [`aca::Driver::reserve_readers_checked`], bound to the exact plan step 7
//! checked (an anchor or plan that moved after it, or a different plan a
//! same-attempt executor settled meanwhile, is refused
//! `reader_anchor_changed` before any reservation is recorded, leaving the
//! change claimed; it never replans), and
//! [`aca::Driver::set_readers_observing`],
//! which keeps every route, journal, writer-app and fleet guard, and calls
//! the source only after the reader app's create or update took effect,
//! immediately before its eligibility proof: an observation never predates
//! the revision it proves. Each observed age is advanced by the local
//! monotonic time since just before the source was called (subtracted at
//! full resolution, rounded up to whole milliseconds), through every later
//! read, and checked again inside the publication in each of its
//! conditional-write attempts (retries included) as the last local step,
//! after that attempt's reads and its fully serialized next snapshot; an
//! unreadable or backwards clock fails closed. This is not an atomic
//! freshness guarantee: the time from that final check to the store's
//! commit (a scheduler pause, the store client's own work, the request in
//! flight) is not covered. A source error
//! after the change publishes
//! nothing and leaves the change claimed. Success is only a sealed
//! `succeeded` outcome. Production ([`work`]) opens the managed enrollment
//! archive from the verified Create, using the control store's identity.
//! This read does not prove effective pin permissions or fleet eligibility.
//! Changes that pass preflight still refuse before a claim without that proof.
use super::*;
use crate::server::cloud_backup;
use crate::server::tenant_provisioning::archive_target;
use crate::server::tenant_provisioning::reader_inputs;
use std::rc::Rc;

/// The trusted caller's evidence for one reader change that the control
/// store cannot supply: a pin-scope proof, a fleet observation source and,
/// for Managed tenants, an authenticated coordination port.
/// Any missing part refuses before the claim. The rest is never a
/// caller's: the tenant's writer archive, the verified create's writer
/// apps and the administrator's stored reader approval are always reread
/// from the store ([`archive_target::for_reader`]).
pub(in crate::server::tenant_provisioning) struct Evidence {
    /// Opened by the trusted caller for the store-bound tenant archive.
    pub(in crate::server::tenant_provisioning) coordination:
        Option<Rc<crate::server::cloud_backup::Sets>>,
    pub(in crate::server::tenant_provisioning) scope: Option<Rc<aca::PinScope>>,
    /// Acquires a fresh observation of the reader app's fleet and the
    /// writer authority (given the reader app's ID). The driver calls it
    /// only after the app's create or update took effect and was read
    /// back, immediately before its eligibility proof; never earlier.
    pub(in crate::server::tenant_provisioning) observe: Option<Observer>,
}

impl Evidence {
    /// The submitted reader profile is input to verify, never a locator
    /// for the controller's own authenticated Blob reads.
    fn production(
        class: &reader_inputs::ReaderClass,
        reader: &archive_target::Reader,
        controller: Option<&str>,
        connect: impl FnOnce(&cloud_backup::Target) -> Result<cloud_backup::Sets, ApiError>,
    ) -> Result<Self, ApiError> {
        let (reader_inputs::ReaderClass::Managed, Some(controller)) = (class, controller) else {
            return Ok(Self::none());
        };
        let approval = reader
            .approval
            .as_ref()
            .ok_or_else(reader_inputs::approval_unavailable)?;
        if !reader_inputs::guid(controller)
            || controller == "00000000-0000-0000-0000-000000000000"
            || !approval.identity.valid()
            || approval.identity.nil_client()
            || reader.archive.writer_identities.is_empty()
            || approval.identity.client_id.eq_ignore_ascii_case(controller)
            || reader.archive.writer_identities.iter().any(|writer| {
                writer.shares(&approval.identity)
                    || writer.client_id.eq_ignore_ascii_case(controller)
            })
        {
            return Err(conflict(
                "reader_enrollment_unproven",
                "strict enrollment requires a controller identity distinct from the workloads",
            ));
        }
        let target = reader.archive.managed_target(Some(controller.to_owned()));
        Ok(Self {
            coordination: Some(Rc::new(connect(&target)?)),
            ..Self::none()
        })
    }

    /// Offline injection point for authenticated permission and fleet evidence.
    #[allow(dead_code)]
    pub(in crate::server::tenant_provisioning) fn collect(
        binding: &aca::evidence::Binding,
        permissions: &dyn aca::evidence::EffectivePermissionSource,
        platform: Box<dyn aca::evidence::FleetReadSource>,
        serving: Box<dyn aca::evidence::ServingReadSource>,
        coordination: Option<Rc<crate::server::cloud_backup::Sets>>,
    ) -> Result<Self, ApiError> {
        let scope = Rc::new(aca::evidence::collect_scope(binding, permissions)?);
        let observing_scope = scope.clone();
        Ok(Self {
            coordination,
            scope: Some(scope),
            observe: Some(Box::new(move |app| {
                aca::evidence::collect_fleet(&observing_scope, app, &*platform, &*serving)
            })),
        })
    }

    /// No controller identity means no managed enrollment port. Legacy
    /// resolution does not use the strict enrollment port.
    pub(super) fn none() -> Self {
        Self {
            coordination: None,
            scope: None,
            observe: None,
        }
    }
}

/// A fresh fleet and writer-authority observation source; see
/// [`Evidence::observe`].
pub(in crate::server::tenant_provisioning) type Observer =
    Box<dyn Fn(&str) -> Result<aca::FleetObservation, ApiError>>;

fn blocked(error: ApiError) -> (Outcome, ApiError) {
    (Outcome::Blocked, error)
}

type Startable = (Journal, Fence, reader_inputs::ReaderClass, Option<u64>);

/// The gates every reader attempt shares, before any evidence is read.
/// Returns the current journal and the fence this attempt would hold
/// once it claims. Evidence bound to another generation is refused.
fn startable(
    objects: &Objects,
    ops: &Operations,
    loaded: &Loaded,
    attempt: &str,
) -> Result<Startable, (Outcome, ApiError)> {
    let intent = &loaded.intent;
    let Payload::SetReaders { fleet, .. } = &intent.payload else {
        return Err(blocked(conflict(
            "profile_unsupported",
            "not a reader change",
        )));
    };
    let (snapshot, _) = objects.read().map_err(blocked)?;
    let journal = ops.journal(&intent.operation_id).map_err(blocked)?;
    if journal.closed
        || snapshot.withdrawn(&intent.tenant_id, &intent.operation_id)
        || matches!(
            holds(&snapshot, intent),
            Some(Slot::Reserved {
                cancellation_requested: true,
                ..
            })
        )
    {
        return Err(blocked(conflict(
            "operation_not_provisionable",
            "the reader change has ended or its cancellation was requested",
        )));
    }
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
    if !matches!(fleet, Fleet::Present { .. }) {
        return Err(blocked(conflict(
            "profile_unsupported",
            "the worker runs only a present reader fleet; a removal is not composed here",
        )));
    }
    let fence = Fence {
        attempt: attempt.to_owned(),
        epoch: journal.claim_epoch(attempt),
    };
    Ok((
        journal,
        fence,
        reader_inputs::classify(&snapshot, &intent.tenant_id),
        snapshot
            .record_for(&intent.tenant_id)
            .map(|route| route.binding_generation),
    ))
}

/// One attempt on the named reader change `operation` with the caller's
/// `evidence`. An error means no operation was selected (an unknown ID or
/// an unreadable record): nothing was claimed or dispatched.
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub(in crate::server::tenant_provisioning) fn work_readers(
    objects: &Objects,
    ops: &Operations,
    proofs: &Proofs,
    evidence: &Evidence,
    adapter: &Adapter<'_>,
    operation: &str,
    attempt: &str,
    now: u64,
) -> Result<Attempt, ApiError> {
    if !is_hex(operation, 32) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "operation_not_found",
            "no such operation",
        ));
    }
    let loaded = ops.load(operation)?;
    let (outcome, error) = match run(
        objects,
        ops,
        proofs,
        Some(evidence),
        adapter,
        &loaded,
        attempt,
        now,
    ) {
        Ok(()) => (Outcome::Applied, None),
        Err((outcome, error)) => (outcome, Some(error)),
    };
    Ok(Attempt {
        intent: loaded.intent,
        outcome,
        error,
    })
}

/// The composition itself, shared by [`work`] and [`work_readers`]:
/// the tenant's archive, the
/// verified create's writer apps and the stored reader approval are always
/// what [`archive_target::for_reader`] rereads, and the retained inputs
/// resolve against them; `evidence` adds only the coordination port, pin scope and observer.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    objects: &Objects,
    ops: &Operations,
    proofs: &Proofs,
    evidence: Option<&Evidence>,
    adapter: &Adapter<'_>,
    loaded: &Loaded,
    attempt: &str,
    now: u64,
) -> Result<(), (Outcome, ApiError)> {
    let intent = &loaded.intent;
    let (initial, fence, class, binding_generation) = startable(objects, ops, loaded, attempt)?;
    let reader = archive_target::for_reader(ops, intent).map_err(blocked)?;
    let held = initial.attempt.as_deref() == Some(attempt);
    let refuse = |mut error: ApiError| {
        error.message = format!("{}; {}", error.message, unclaimed(held));
        blocked(error)
    };
    let live;
    let evidence = match evidence {
        Some(evidence) => evidence,
        None => {
            live = Evidence::production(
                &class,
                &reader,
                proofs
                    .source
                    .as_ref()
                    .and_then(|(source, _)| source.controller()),
                |target| cloud_backup::azure::connect(target, None),
            )
            .map_err(refuse)?;
            &live
        }
    };
    let (resolved, verified) = reader_inputs::dispatch_change(
        ops,
        class,
        loaded,
        &reader,
        evidence.coordination.as_deref(),
        binding_generation,
    )
    .map_err(refuse)?;
    if let Some(scope) = &evidence.scope {
        scope
            .check_reader(objects, intent, &fence, &reader, &resolved)
            .map_err(blocked)?;
    }
    let materialization = reader_inputs::Materialization::of(ops, &intent.operation_id, &resolved);
    let endpoint = resolved.endpoint;
    let bodies = resolved.profile.bodies().clone();
    let bound = resolved
        .profile
        .require_bound_creates(&intent.operation_id)
        .is_ok()
        .then_some(intent.operation_id.as_str());
    let preflighted = proofs.preflight(resolved.profile).map_err(blocked)?;
    let scope = evidence.scope.as_ref().ok_or_else(|| {
        let mut error = pin_scope_unproven();
        error.message = format!("{}; {}", error.message, unclaimed(held));
        blocked(error)
    })?;
    scope.check(intent, &fence).map_err(blocked)?;
    let app = &resolved.reader.resource;
    // Only its presence is checked here: the driver calls it after the
    // change, never before.
    let observe = evidence.observe.as_ref().ok_or_else(|| {
        blocked(ApiError::new(
            StatusCode::CONFLICT,
            "fleet_observation_unavailable",
            format!(
                "no fleet observation source is available; {}",
                unclaimed(held)
            ),
        ))
    })?;
    aca::readers_precheck(ops, objects, intent, Some(&endpoint)).map_err(blocked)?;
    let enrollment = verified
        .as_ref()
        .map(|verified| reader_inputs::CredentialEnrollment {
            port: evidence
                .coordination
                .as_deref()
                .expect("verified through this port"),
            verified,
        });
    let (checked, action) = anchored(
        ops,
        objects,
        loaded,
        &reader.writer_apps,
        app,
        &endpoint,
        enrollment,
    )
    .map_err(blocked)?;
    let scale = resolved
        .reader_create_operation
        .as_ref()
        .is_some_and(|id| id != &intent.operation_id);
    if resolved.key_secret_ref.is_some()
        && (checked.installed.is_none() || scale != matches!(action, ReaderAction::Update))
    {
        return Err(blocked(conflict(
            "reader_anchor_mismatch",
            "the encrypted reader action does not match its settled installation",
        )));
    }
    materialization.check(ops).map_err(blocked)?;
    // A plan or prerequisite verify alone can still precede a fresh PUT.
    // A create step, even if uncertain, can only be reconciled read-only.
    let create = aca::create_action(intent, &resolved.reader);
    let admission = enrollment.map(|proof| (proof, resolved.capacity_bytes));
    if let Some(installed) = &checked.installed {
        if (scale && aca::reader_update_dispatched(&initial))
            || (!scale && initial.steps.iter().any(|step| step.action == create))
        {
            installed.check_enrollment(enrollment).map_err(blocked)?;
        } else {
            installed
                .admit_reader(admission, &bodies[app])
                .map_err(blocked)?;
        }
    }
    let arm = adapter(bound, &bodies).map_err(blocked)?;
    let journal = ops.journal(&intent.operation_id).map_err(blocked)?;
    let created = journal.steps.iter().any(|step| step.action == create);
    if matches!(action, ReaderAction::Create) && !created {
        // The identity GET can outlive the attempt. Do not acquire credentials
        // for a withdrawn change or one another executor has advanced.
        let recheck = || {
            let (current, owner, class, generation) =
                startable(objects, ops, loaded, attempt).map_err(|(_, error)| error)?;
            if owner != fence
                || current != journal
                || generation != binding_generation
                || matches!(class, reader_inputs::ReaderClass::Managed) != verified.is_some()
            {
                return Err(conflict(
                    "operation_not_provisionable",
                    "the reader change moved during identity verification",
                ));
            }
            scope.check(intent, &fence)?;
            Ok(enrollment)
        };
        arm.stage_reader_secrets(
            app,
            &intent.tenant_id,
            &resolved.token_secret_ref,
            &resolved.secrets,
            &resolved.identity,
            &recheck,
        )
        .map_err(blocked)?;
        if resolved.key_secret_ref.is_some() {
            recheck().map_err(blocked)?;
        }
    }
    // A change with no journaled step has nothing to recover: it can only
    // dispatch the plan's new create or in-place update, so one the
    // adapter cannot make is refused here, before claiming would strand
    // it. Nor has one this attempt claimed whose every step is a settled
    // read-only verify of its plan or a pre-existing profile resource
    // (`aca::reader_steps_read_only`): the driver would still need the
    // same new action, so it is refused before re-recording, reserving or
    // reading anything for it. A change with any other journaled step (an
    // uncertain one, a handle, a create or update) is resumed instead:
    // its handles are polled and read back, an uncertain step stays
    // unknown, and the driver refuses a later new action unrecorded
    // (`blocked`, its claim standing). Each refusal writes nothing, so a
    // same-attempt executor running meanwhile is unaffected by it.
    let held_now = journal.attempt.as_deref() == Some(attempt);
    let untouched = if journal.steps.is_empty() {
        // A same-attempt claim with no step stands; the refusal made no
        // new claim and this run recorded, reserved and sent nothing.
        Some(if held_now {
            format!(
                "{}; this run recorded, reserved and dispatched nothing",
                unclaimed(true)
            )
        } else {
            format!("{}, recorded or reserved", unclaimed(false))
        })
    } else if held_now && aca::reader_steps_read_only(&journal, intent, &preflighted) {
        // Earlier runs of this attempt may have recorded the
        // materialization, reserved the slot or withdrawn the endpoint:
        // all of it stands as they left it.
        Some(format!(
            "{}; its journal holds only settled read-only verifies, which \
             stand with whatever earlier runs recorded, reserved or withdrew; \
             this run recorded, reserved, withdrew and dispatched nothing",
            unclaimed(true)
        ))
    } else {
        None
    };
    if let Some(untouched) = untouched {
        let refusal = match action {
            ReaderAction::Create if !arm.dispatches_new_creates() => Some((
                "create_primitive_unproven",
                "the ARM adapter has no proven create-only primitive for the reader app",
            )),
            ReaderAction::Update if !arm.dispatches_new_updates() => Some((
                "update_fence_unproven",
                "the ARM adapter has no proven conditional update (If-Match/ETag fence) for the reader app's in-place update",
            )),
            ReaderAction::Create | ReaderAction::Update => None,
        };
        if let Some((code, why)) = refusal {
            return Err(blocked(ApiError::new(
                StatusCode::CONFLICT,
                code,
                format!("{why}; {untouched}"),
            )));
        }
    }
    if let Some(proof) = enrollment {
        proof
            .verified
            .reverify(proof.port)
            .and_then(|()| proof.current())
            .map_err(|_| {
                blocked(ApiError::new(
                    StatusCode::CONFLICT,
                    "reader_enrollment_stale",
                    format!("strict enrollment evidence moved; {}", unclaimed(held)),
                ))
            })?;
    }
    // The claim: from here every error leaves the operation claimed.
    let driver = aca::Driver::new(ops, &*arm, intent, attempt, None, POLLS)
        .map_err(claim_refused)?
        .with_reader_admission(admission);
    let claimed = |error| claimed(ops, intent, attempt, error);
    // Recorded before any effect: no reservation, route or ARM mutation
    // precedes it. Once a successor reader create has been journaled,
    // reconcile against the original records without rematerializing.
    let installed = verified.as_ref().filter(|_| checked.installed.is_some());
    let dispatched = if scale {
        aca::reader_update_dispatched(&journal)
    } else {
        created
    };
    if !dispatched || installed.is_none() {
        if let Some(verified) = &verified
            && !scale
        {
            materialization
                .record_enrollment(ops, driver.fence(), verified)
                .map_err(claimed)?;
        }
        materialization
            .record(ops, driver.fence())
            .map_err(claimed)?;
    }
    if let Some(verified) = installed {
        materialization
            .confirm_enrollment(
                ops,
                verified,
                (!scale && !created).then_some(driver.fence()),
            )
            .map_err(claimed)?;
    }
    driver
        .reserve_readers_checked(objects, Some(&endpoint), &checked, now)
        .map_err(claimed)?;
    let sealed = driver
        .set_readers_observing(objects, Some(&preflighted), Some(scope), &**observe, now)
        .map_err(claimed)?;
    match sealed.outcome() {
        TerminalOutcome::Succeeded { .. } => Ok(()),
        _ => Err((
            Outcome::Failed,
            conflict(
                "reader_change_not_applied",
                "the reader change was sealed without succeeding",
            ),
        )),
    }
}

/// The cloud action a present reader plan dispatches for the reader app
/// (`aca::Driver::apply_readers`): an in-place update of the one reader
/// app it plans, else a create of the profile's.
#[derive(Clone, Copy)]
enum ReaderAction {
    Create,
    Update,
}

/// The verified create's writer apps must be exactly the writers the
/// change plans against (its persisted plan's, else the tenant's current
/// anchor's; ASCII case-insensitively), and the profile's reader app the
/// one reader app it plans, never a writer. Read-only, before the claim.
/// Returns the exact plan checked (the reservation is bound to it and
/// never replans) and the action that plan takes on the reader app.
fn anchored(
    ops: &Operations,
    objects: &Objects,
    loaded: &Loaded,
    writer_apps: &[String],
    app: &str,
    endpoint: &str,
    enrollment: Option<reader_inputs::CredentialEnrollment<'_>>,
) -> Result<(aca::PlannedApps, ReaderAction), ApiError> {
    let plan =
        aca::reader_apps_with_enrollment(ops, objects, &loaded.intent, Some(endpoint), enrollment)?;
    let set = |apps: &[String]| {
        apps.iter()
            .map(|app| app.to_ascii_lowercase())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let planned = set(&plan.writers);
    if set(writer_apps) != planned {
        return Err(conflict(
            "reader_anchor_mismatch",
            "the verified create's writer apps are not the writers the reader change plans against",
        ));
    }
    let app = app.to_ascii_lowercase();
    if planned.contains(&app) || set(&plan.readers).iter().any(|reader| *reader != app) {
        return Err(conflict(
            "reader_app_mismatch",
            "the profile's reader app is not the reader app the change plans",
        ));
    }
    let action = if plan.readers.is_empty() {
        ReaderAction::Create
    } else {
        ReaderAction::Update
    };
    Ok((plan, action))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{
        Begin, CONTROL, FakeArm, NOW, PREFIX, World, full, refused, world, writer,
    };
    use super::*;
    use crate::server::authority::{HeadRef, Phase, Record as Authority};
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};
    use crate::server::control_state::{ReadRouting, Route};
    use crate::server::principal_envelope;
    use crate::server::tenant_provisioning::reader_inputs::{Approval, Archive};
    use aca::{Arm, FleetObservation, Observed, PinScope, ReplicaStatus, Revisions, Verb};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    const ENV: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env";
    const ENDPOINT: &str = "https://contoso-reader.internal.contoso.example";
    const AUDIENCE: &str = "vlite-reader-contoso";
    const TOKEN_REF: &str = "reader-admin-token";
    const READER_MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-reader";
    const READER_CLIENT: &str = "11111111-2222-4333-8444-555555555555";
    const HEAD: &str = "20260101T000000Z-0123456789abcdef";
    const ATTEMPT: &str = "worker-r";

    fn reader_app() -> String {
        named("contoso-reader")
    }

    /// A container app beside the writer, in its resource group.
    fn named(name: &str) -> String {
        writer("contoso").replace("contoso-writer", name)
    }

    fn archive(tenant: &str) -> Archive {
        Archive {
            tenant_id: tenant.into(),
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
            writer_identities: vec![reader_inputs::Identity {
                resource_id: READER_MI.replace("contoso-reader", "contoso-writer"),
                client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            }],
            control_projection: Some(archive_target::tests::projection()),
        }
    }

    fn identity() -> reader_inputs::Identity {
        reader_inputs::Identity {
            resource_id: READER_MI.into(),
            client_id: READER_CLIENT.into(),
        }
    }

    /// The retained reader pair for `app`, exactly as the canonical
    /// generator emits it (ha-reader-identity-contract: no second, divergent
    /// hand-written body); `log` varies its memory (so its configuration
    /// digest) for an in-place update. Every change shares one public key
    /// bundle, so an update keeps its generation's exact files
    /// (ha-reader-materialization-journal); `edit` varies the spec.
    fn generated(
        tenant: &str,
        app: &str,
        log: &str,
        edit: impl FnOnce(&mut reader_inputs::Spec),
    ) -> reader_inputs::Generated {
        static KEYS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let mut spec = reader_inputs::Spec {
            encrypted_operation: None,
            tenant_id: tenant.into(),
            reader_app_id: app.into(),
            environment_id: ENV.into(),
            location: "westus2".into(),
            endpoint: ENDPOINT.into(),
            audience: AUDIENCE.into(),
            image: format!("example.azurecr.io/vlite@sha256:{}", "a".repeat(64)),
            generation: 1,
            token_secret_ref: TOKEN_REF.into(),
            projection_deployment_id: None,
            min_replicas: 1,
            max_replicas: 2,
            cpu: 0.5,
            memory: if log == "info" { "1Gi" } else { "2Gi" }.into(),
            capacity_bytes: 1_073_741_824,
            staleness_bound_ms: 30000,
            reader_poll_interval_ms: 1000,
            s_ctl_ms: 30000,
            poll_interval_ms: 1000,
            skew_ms: 5000,
            max_lifetime_ms: 300000,
            readiness_propagation_ms: 10000,
            control_object: "control/contoso.json".into(),
            archive: archive(tenant),
            identity: identity(),
            public_keys: KEYS
                .get_or_init(|| principal_envelope::generate("k1", 1).unwrap().1)
                .clone(),
        };
        edit(&mut spec);
        reader_inputs::generate(&spec).unwrap()
    }

    /// The writer provisioned by the worker, activated and released: the
    /// sealed anchor a reader change plans against.
    fn activated(w: &World, arm: &FakeArm) -> String {
        activated_with_profile(w, arm, false)
    }

    fn activated_with_profile(w: &World, arm: &FakeArm, managed: bool) -> String {
        let id = w.submit("a", "contoso");
        if managed {
            let intent = w.ops.load(&id).unwrap().intent;
            w.objects
                .update(NOW, |snapshot| {
                    snapshot.mark_writer_profile(
                        &intent.tenant_id,
                        &id,
                        crate::server::authority::WriterProfile::DisposableV1,
                    )
                })
                .unwrap();
        }
        let done = w.attempt(&full(), arm, None);
        assert_eq!(done.outcome, Outcome::Provisioned);
        let intent = done.intent;
        let route = Route {
            reader: None,
            ..Route::dedicated_for_test(&intent.tenant_id, 1)
        };
        crate::server::tenant_provisioning::activate(
            &w.ops,
            &w.objects,
            &intent,
            &route,
            &sha256_hex(b"p"),
            NOW,
        )
        .unwrap();
        w.ops.release(&w.objects, &intent, NOW).unwrap();
        intent.tenant_id
    }

    /// One accepted present reader change.
    struct Reader {
        tenant: String,
        app: String,
        id: String,
        profile: Vec<u8>,
        scaling: Vec<u8>,
    }

    fn accept(w: &World, tenant: &str, app: &str, log: &str) -> Reader {
        accept_with(w, tenant, app, log, |_| {})
    }

    /// [`accept`] of the spec `edit` varies.
    fn accept_with(
        w: &World,
        tenant: &str,
        app: &str,
        log: &str,
        edit: impl FnOnce(&mut reader_inputs::Spec),
    ) -> Reader {
        accept_generated(w, tenant, app, generated(tenant, app, log, edit))
    }

    fn accept_generated(
        w: &World,
        tenant: &str,
        app: &str,
        reader_inputs::Generated { profile, scaling }: reader_inputs::Generated,
    ) -> Reader {
        let payload = Payload::SetReaders {
            tenant_id: tenant.into(),
            fleet: Fleet::Present {
                min_replicas: 1,
                max_replicas: 2,
                reader_profile: sha256_hex(&profile),
                scaling_rule: sha256_hex(&scaling),
                read_routing: ReadRouting::WriterOnly,
            },
        };
        let id = w
            .ops
            .accept(
                "admin-1",
                &sha256_hex(&profile)[..16],
                &payload,
                &[profile.clone(), scaling.clone()],
                NOW,
            )
            .unwrap()
            .intent
            .operation_id;
        let reader = Reader {
            tenant: tenant.into(),
            app: app.into(),
            id,
            profile,
            scaling,
        };
        // The administrator's separately stored approval of exactly this
        // pair, bound to the tenant's linked deployment and generation.
        let request = archive_target::ApprovalRequest {
            deployment_id: "contoso-ha".into(),
            generation: 1,
            approval: reader.approval(),
        };
        archive_target::approve_readers(&w.ops, &request).unwrap();
        reader
    }

    impl Reader {
        /// Where [`accept_with`] stored this pair's approval.
        fn approval_object(&self) -> String {
            format!(
                "{PREFIX}/reader-approvals/{}/g1/{}-{}.json",
                self.tenant,
                sha256_hex(&self.profile),
                sha256_hex(&self.scaling)
            )
        }

        /// Replaces the stored approval with `edit` of it (no create-only
        /// path can do this: tamper), returning the original bytes.
        fn tamper_approval(&self, w: &World, edit: impl FnOnce(&mut Value)) -> Vec<u8> {
            let name = self.approval_object();
            let original = w.memory.raw(&name).unwrap();
            let mut value: Value = serde_json::from_slice(&original).unwrap();
            edit(&mut value);
            w.memory.delete(&name).unwrap();
            w.memory
                .put(&name, &serde_json::to_vec(&value).unwrap(), Cond::Create)
                .unwrap();
            original
        }

        fn approval(&self) -> Approval {
            Approval {
                reader_profile: sha256_hex(&self.profile),
                scaling_rule: sha256_hex(&self.scaling),
                tenant_id: self.tenant.clone(),
                reader_app_id: self.app.clone(),
                environment_id: ENV.into(),
                endpoint: ENDPOINT.into(),
                audience: AUDIENCE.into(),
                token_secret_ref: TOKEN_REF.into(),
                key_secret_ref: None,
                delivery: reader_inputs::approved_delivery_for_test(
                    &serde_json::from_slice(&self.profile).unwrap(),
                ),
                identity: identity(),
            }
        }

        /// The trusted evidence the store cannot supply (the pin scope and
        /// a fresh observation source), observing through `observe`; the
        /// approval and writer apps are the store's.
        fn evidence(&self, observe: Observer) -> Evidence {
            Evidence {
                coordination: None,
                scope: Some(Rc::new(PinScope::for_test())),
                observe: Some(observe),
            }
        }

        /// The retained profile's desired bodies, by resource ID.
        fn bodies(&self) -> BTreeMap<String, Value> {
            let doc: Value = serde_json::from_slice(&self.profile).unwrap();
            doc["resources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| (r["id"].as_str().unwrap().to_owned(), r["body"].clone()))
                .collect()
        }
    }

    /// The writer serving its head at epoch 1 and one replica of `app`'s
    /// `revision` bound to it.
    fn fleet(app: &str, revision: &str) -> FleetObservation {
        fleet_aged(app, revision, 100, 1_000)
    }

    /// [`fleet`] with its replica's age and staleness bound.
    fn fleet_aged(app: &str, revision: &str, age_ms: u64, bound_ms: u64) -> FleetObservation {
        fleet_for(app, revision, age_ms, bound_ms, 0x1234, 3)
    }

    fn fleet_for(
        app: &str,
        revision: &str,
        age_ms: u64,
        bound_ms: u64,
        lineage: u64,
        binding_generation: u64,
    ) -> FleetObservation {
        let authority = Authority {
            schema: "vlite.writer-authority/1".into(),
            installation_id: "install".into(),
            scope_id: "scope".into(),
            lineage: format!("{lineage:016x}"),
            writer_id: Some("a".repeat(32)),
            epoch: 1,
            revision: "b".repeat(32),
            phase: Phase::Serving,
            base: None,
            head: Some(HeadRef {
                epoch: 1,
                set_id: HEAD.into(),
                manifest_sha256: "c".repeat(64),
                index_sha256: None,
                sequence: 1,
                chain_sha256: "d".repeat(64),
            }),
            claimed_unix_ms: Some(NOW),
            binding: None,
            writer_profile: None,
            maintenance: None,
            planned: None,
        };
        FleetObservation::for_test(
            authority,
            vec![ReplicaStatus {
                replica: "replica-0".into(),
                app: app.into(),
                revision: revision.into(),
                set_id: HEAD.into(),
                applied_sequence: 1,
                lineage,
                binding_generation,
                epoch: 1,
                age_ms,
                bound_ms,
                failed: false,
            }],
        )
    }

    /// The ARM calls sent when each observation was acquired.
    type Log = Rc<RefCell<Vec<usize>>>;

    /// The active revision ARM reads for `app` now, if any.
    fn active(arm: &FakeArm, app: &str) -> Option<String> {
        match arm.read(app).unwrap() {
            Some(Observed {
                revisions: Revisions::Complete(revisions),
                ..
            }) => revisions.into_iter().find(|r| r.active).map(|r| r.name),
            _ => None,
        }
    }

    /// A fresh source: it observes the fleet of the revision ARM reports
    /// at the time it is called (a replica cannot run a revision that does
    /// not exist yet), logging when.
    fn observer(arm: &FakeArm, log: &Log) -> Observer {
        let (arm, log) = (arm.clone(), log.clone());
        Box::new(move |app: &str| {
            log.borrow_mut().push(arm.calls());
            let revision = active(&arm, app).ok_or_else(|| {
                conflict("fleet_unobservable", "the reader app runs no revision yet")
            })?;
            Ok(fleet(app, &revision))
        })
    }

    /// A fresh source whose replica is `age_ms` old against `bound_ms`;
    /// the next ARM read (the driver's, after the observation) blocks for
    /// `delay_ms`, and `then` runs as the source returns.
    fn timed(arm: &FakeArm, (age_ms, bound_ms): (u64, u64), delay_ms: u64, then: fn()) -> Observer {
        let arm = arm.clone();
        Box::new(move |app: &str| {
            let revision = active(&arm, app).ok_or_else(|| {
                conflict("fleet_unobservable", "the reader app runs no revision yet")
            })?;
            arm.delay_next_read(delay_ms);
            then();
            Ok(fleet_aged(app, &revision, age_ms, bound_ms))
        })
    }

    /// The reader's pre-existing environment, exactly as profiled.
    fn environment(w: &World, arm: &FakeArm, reader: &Reader) {
        let resolved = reader_inputs::resolve(
            reader_inputs::legacy_for_test(),
            &w.ops.load(&reader.id).unwrap(),
            &[writer("contoso")],
            Some(&archive(&reader.tenant)),
            Some(&reader.approval()),
        )
        .unwrap();
        let env = resolved
            .profile
            .resources()
            .iter()
            .find(|d| d.resource == ENV)
            .unwrap();
        arm.exists(
            ENV,
            Observed {
                owner: None,
                config_digest: env.config_digest.clone(),
                succeeded: true,
                revisions: Revisions::NotApplicable,
                mounts: false,
            },
        );
    }

    type Adapted = RefCell<Vec<BTreeMap<String, Value>>>;

    /// Everything a refusal must leave untouched.
    fn state(w: &World, id: &str) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        (w.memory.raw(CONTROL), w.journal_object(id))
    }

    /// One reader attempt; `adapted` keeps the bodies of each adapter built.
    fn attempt(
        w: &World,
        (proofs, evidence): (&Proofs, &Evidence),
        arm: &FakeArm,
        id: &str,
        attempt: &str,
        adapted: &Adapted,
    ) -> Attempt {
        let adapter =
            |_: Option<&str>, bodies: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                adapted.borrow_mut().push(bodies.clone());
                Ok(Box::new(arm.clone()))
            };
        work_readers(
            &w.objects, &w.ops, proofs, evidence, &adapter, id, attempt, NOW,
        )
        .unwrap()
    }

    fn setup() -> (World, FakeArm, Reader) {
        let w = world();
        let arm = FakeArm::default();
        let tenant = activated(&w, &arm);
        let reader = accept(&w, &tenant, &reader_app(), "info");
        environment(&w, &arm, &reader);
        (w, arm, reader)
    }

    fn dd009_setup(managed: bool) -> (World, FakeArm, Reader) {
        let w = world();
        let arm = FakeArm::default();
        let tenant = activated_with_profile(&w, &arm, managed);
        let reader = accept(&w, &tenant, &reader_app(), "info");
        environment(&w, &arm, &reader);
        (w, arm, reader)
    }

    struct Managed {
        w: World,
        arm: FakeArm,
        reader: Reader,
        port: Rc<crate::server::cloud_backup::Sets>,
        meta: Arc<Memory>,
        verified: crate::server::reader_apply::enrollment::VerifiedEnrollment,
    }

    impl Managed {
        fn new() -> Self {
            use crate::server::reader_apply::enrollment::{self, Expect};
            use crate::server::writer_fence::first_head::{decode_first_head, first_head_name};
            let (w, arm, legacy) = dd009_setup(true);
            let (env, _, _) = enrollment::tests::setup_strict_ha();
            let mut profile: Value = serde_json::from_slice(&legacy.profile).unwrap();
            let bytes = serde_json::to_vec(&profile["files"][2]["content"]).unwrap();
            enrollment::tests::publish(&env, &bytes);
            let route_generation = w
                .objects
                .read()
                .unwrap()
                .0
                .record_for(&legacy.tenant)
                .unwrap()
                .binding_generation;
            let epoch = env.sets.read_authority().unwrap().unwrap().record.epoch;
            let first_name = first_head_name("vlite/prod/", epoch);
            let mut first = decode_first_head(&env.meta.raw(&first_name).unwrap()).unwrap();
            first.memory_binding_generation = route_generation;
            env.meta.set_raw(&first_name, &first.encode().unwrap());
            let prefix = archive(&legacy.tenant).prefix;
            for store in [&env.meta, &env.data] {
                for name in store.names() {
                    if let Some(suffix) = name.strip_prefix("vlite/prod/") {
                        store.set_raw(&format!("{prefix}{suffix}"), &store.raw(&name).unwrap());
                    }
                }
            }
            let port = Rc::new(crate::server::cloud_backup::Sets::new(
                env.meta.clone(),
                env.data.clone(),
                false,
                prefix.clone(),
            ));
            let verified = enrollment::verify(
                &port,
                &prefix,
                &bytes,
                Expect {
                    lifecycle: None,
                    route_binding_generation: route_generation,
                },
            )
            .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            profile["files"][0]["content"]["enrollment_target"] =
                serde_json::to_value(verified.target()).unwrap();
            let reader = accept_generated(
                &w,
                &legacy.tenant,
                &legacy.app,
                reader_inputs::Generated {
                    profile: serde_json::to_vec(&profile).unwrap(),
                    scaling: legacy.scaling,
                },
            );
            Self {
                w,
                arm,
                reader,
                port,
                meta: env.meta,
                verified,
            }
        }

        fn evidence(&self) -> Evidence {
            let mut evidence = self.reader.evidence(observer(&self.arm, &Log::default()));
            evidence.coordination = Some(self.port.clone());
            evidence
        }

        fn authority_name(&self) -> String {
            format!("{}authority.json", archive(&self.reader.tenant).prefix)
        }

        /// `evidence` with a collected pin scope, whose lease is live.
        fn collected_evidence(&self) -> Evidence {
            let mut evidence = collected_with(
                &self.w,
                &self.reader,
                &self.arm,
                Rc::new(std::cell::Cell::new(aca::evidence::Completeness::Complete)),
                Some(&self.port),
            );
            evidence.coordination = Some(self.port.clone());
            evidence
        }

        fn enrollment_name(&self) -> String {
            let key = sha256_hex(self.reader.app.to_ascii_lowercase().as_bytes());
            format!(
                "{PREFIX}/reader-materializations/{}/{}/g1/enrollment.json",
                self.reader.tenant,
                &key[..32]
            )
        }
    }

    #[test]
    fn managed_worker_reads_the_create_archive_without_granting_pin_access() {
        let f = Managed::new();
        let id = &f.reader.id;
        let loaded = f.w.ops.load(id).unwrap();
        let stored = archive_target::for_reader(&f.w.ops, &loaded.intent).unwrap();
        let controller = "99999999-8888-4777-8666-555555555555";
        let class = reader_inputs::ReaderClass::Managed;
        let before = state(&f.w, id);
        let evidence = Evidence::production(&class, &stored, Some(controller), |target| {
            assert_eq!(target.account, "contosoarchive");
            assert_eq!(target.container, "sets");
            assert_eq!(
                target.coordination_container.as_deref(),
                Some("coordination")
            );
            assert_eq!(target.prefix, "tenants/contoso/");
            assert_eq!(target.client_id.as_deref(), Some(controller));
            assert_eq!(target.auth, cloud_backup::AuthMode::ManagedIdentity);
            assert!(target.endpoint.is_none());
            Ok((*f.port).clone())
        })
        .unwrap();
        let adapted = Adapted::default();
        let run = || attempt(&f.w, (&full(), &evidence), &f.arm, id, ATTEMPT, &adapted);
        refused(&run(), Outcome::Blocked, "pin_scope_unproven");
        f.meta.remove(&f.verified.binding().claim.name);
        refused(&run(), Outcome::Blocked, "reader_enrollment_unproven");
        assert!(adapted.borrow().is_empty());
        assert_eq!(state(&f.w, id), before);
    }

    #[test]
    fn production_reader_refuses_workload_identities_and_missing_approval_before_archive_access() {
        let f = Managed::new();
        let id = &f.reader.id;
        let before = state(&f.w, id);
        let directory = tempfile::tempdir().unwrap();
        let run = |client: &str| {
            let proofs = Proofs::production(directory.path(), Some(client.into()), NOW);
            f.w.attempt(&proofs, &f.arm, Some(id))
        };
        for client in [
            READER_CLIENT,
            "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE",
            "00000000-0000-0000-0000-000000000000",
            "invalid",
        ] {
            let done = run(client);
            refused(&done, Outcome::Blocked, "reader_enrollment_unproven");
            assert!(done.error.unwrap().message.contains("controller identity"));
        }
        f.w.memory.delete(&f.reader.approval_object()).unwrap();
        refused(
            &run("99999999-8888-4777-8666-555555555555"),
            Outcome::Blocked,
            "reader_approval_unavailable",
        );
        assert_eq!(state(&f.w, id), before);
    }

    #[test]
    fn dd009_profile_disagreement_or_bad_authority_refuses_without_fallback() {
        for (case, expected) in [
            ("unmarked", "reader_profile_mismatch"),
            ("missing", "writer_authority_missing"),
            ("invalid", "writer_authority_invalid"),
            ("unavailable", "writer_authority_unavailable"),
            ("legacy-profile", "reader_enrollment_required"),
            ("missing-claim", "reader_enrollment_unproven"),
            ("route-generation", "reader_enrollment_unproven"),
        ] {
            let mut f = Managed::new();
            let name = f.authority_name();
            match case {
                "unmarked" => {
                    let mut record: Value =
                        serde_json::from_slice(&f.meta.raw(&name).unwrap()).unwrap();
                    record.as_object_mut().unwrap().remove("writer_profile");
                    f.meta.set_raw(&name, &serde_json::to_vec(&record).unwrap());
                }
                "missing" => f.meta.remove(&name),
                "invalid" => f.meta.set_raw(&name, b"{}"),
                "unavailable" => f.meta.fault(Op::Get, &name, Fault::Refuse, 0, 2),
                "legacy-profile" => {
                    f.reader = accept(&f.w, &f.reader.tenant, &f.reader.app, "debug");
                }
                "missing-claim" => f.meta.remove(&f.verified.binding().claim.name),
                "route-generation" => {
                    let first_name = &f.verified.binding().first_head.name;
                    let mut first = crate::server::writer_fence::first_head::decode_first_head(
                        &f.meta.raw(first_name).unwrap(),
                    )
                    .unwrap();
                    first.memory_binding_generation = 42;
                    f.meta.set_raw(first_name, &first.encode().unwrap());
                }
                _ => unreachable!(),
            }
            let (store, objects, ops) = recording(&f.w);
            let calls = f.arm.calls();
            let adapted = std::cell::Cell::new(0);
            let adapter =
                |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                    adapted.set(adapted.get() + 1);
                    Ok(Box::new(f.arm.clone()))
                };
            reader_inputs::RESOLVE_CALLS.set(0);
            let done = work_readers(
                &objects,
                &ops,
                &full(),
                &f.evidence(),
                &adapter,
                &f.reader.id,
                ATTEMPT,
                NOW,
            )
            .unwrap();
            refused(&done, Outcome::Blocked, expected);
            if case == "route-generation" {
                assert!(
                    done.error
                        .as_ref()
                        .unwrap()
                        .message
                        .contains("strict enrollment lifecycle or route differs")
                );
            }
            assert_eq!(adapted.get(), 0, "{case}");
            assert_eq!(reader_inputs::RESOLVE_CALLS.get(), 0, "{case}");
            assert_eq!(f.arm.calls(), calls);
            assert!(ops.journal(&f.reader.id).unwrap().attempt.is_none());
            let binding = aca::evidence::Binding::for_reader(
                &ops,
                &objects,
                &done.intent,
                ATTEMPT,
                Some(&f.port),
            )
            .unwrap_err();
            assert_eq!(binding.code, expected, "{case}");
            assert!(
                store
                    .take()
                    .iter()
                    .all(|(op, _, _)| matches!(op, Op::Get | Op::List))
            );
        }
    }

    #[test]
    fn dd009_authority_moving_before_the_claim_is_stale_and_claims_nothing() {
        for object in ["authority", "claim", "first-head"] {
            let f = Managed::new();
            let evidence = f.evidence();
            let (control, calls) = (f.w.memory.raw(CONTROL), f.arm.calls());
            let name = match object {
                "authority" => f.authority_name(),
                "claim" => f.verified.binding().claim.name.clone(),
                _ => f.verified.binding().first_head.name.clone(),
            };
            let adapter =
                |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                    // Same authentic bytes, a different ETag: never a fresh claim.
                    f.meta.set_raw(&name, &f.meta.raw(&name).unwrap());
                    Ok(Box::new(f.arm.clone()))
                };
            let done = work_readers(
                &f.w.objects,
                &f.w.ops,
                &full(),
                &evidence,
                &adapter,
                &f.reader.id,
                ATTEMPT,
                NOW,
            )
            .unwrap();
            refused(&done, Outcome::Blocked, "reader_enrollment_stale");
            assert!(
                done.error
                    .unwrap()
                    .message
                    .ends_with("; nothing was claimed")
            );
            assert!(f.w.ops.journal(&f.reader.id).unwrap().attempt.is_none());
            assert_eq!((f.w.memory.raw(CONTROL), f.arm.calls()), (control, calls));
            assert!(
                !f.w.memory
                    .names()
                    .iter()
                    .any(|name| name.contains("/reader-materializations/"))
            );
        }
    }

    /// Where an uninterrupted Managed run records the reader app's create.
    fn managed_create_index() -> usize {
        let f = Managed::new();
        let done = attempt(
            &f.w,
            (&full(), &f.evidence()),
            &f.arm,
            &f.reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        let steps = f.w.ops.journal(&f.reader.id).unwrap().steps;
        steps
            .iter()
            .position(|step| step.action.resource == f.reader.app)
            .unwrap()
    }

    /// Runs `f`'s attempt (its fault already armed) and checks the fresh
    /// create recorded at `at` was refused locally with `code`: nothing
    /// sent, the spent step settled with that code, the route unchanged,
    /// and a retry reading only the settled refusal, never replaying it.
    fn refused_before_send(f: &Managed, at: usize, code: &str) {
        let (calls, route) = (f.arm.calls(), route_reader(&f.w, &f.reader.tenant));
        let evidence = f.collected_evidence();
        let run = || {
            attempt(
                &f.w,
                (&full(), &evidence),
                &f.arm,
                &f.reader.id,
                ATTEMPT,
                &Adapted::default(),
            )
        };
        let done = run();
        assert_eq!(f.arm.calls(), calls, "{code}: a reader create was sent");
        refused(&done, Outcome::Failed, code);
        let journal = f.w.ops.journal(&f.reader.id).unwrap();
        assert_eq!(journal.steps.len(), at + 1);
        assert!(
            journal.steps[at]
                .action
                .resource
                .eq_ignore_ascii_case(&f.reader.app)
        );
        assert_eq!(journal.steps[at].action.operation, "create-app");
        assert_eq!(
            journal.steps[at].outcome,
            StepOutcome::Settled {
                observed: format!("failed:{code}")
            }
        );
        assert_eq!(route_reader(&f.w, &f.reader.tenant), route);
        assert!(f.w.ops.terminal(&f.reader.id).unwrap().is_none());
        // Spent: never replayed, whatever refuses the retry.
        assert!(run().error.is_some());
        assert_eq!(f.arm.calls(), calls);
        assert_eq!(f.w.ops.journal(&f.reader.id).unwrap(), journal);
        assert_eq!(route_reader(&f.w, &f.reader.tenant), route);
    }

    /// The admitted authority moving while the fresh reader create is
    /// recorded: the final pre-send check rereads it, so the spent create
    /// is never sent, and a retry only reads the settled refusal.
    #[test]
    fn dd009_authority_moving_while_the_create_is_recorded_never_sends() {
        let at = managed_create_index();
        let f = Managed::new();
        let (memory, id) = (f.w.memory.clone(), f.reader.id.clone());
        let (meta, authority) = (f.meta.clone(), f.authority_name());
        pause_at(
            &f.w.memory,
            Op::Put,
            &f.w.ops.name(&f.reader.id, "journal.json"),
            move || {
                let journal = Operations::new(memory.clone(), PREFIX)
                    .journal(&id)
                    .unwrap();
                if journal.steps.len() != at
                    || journal
                        .steps
                        .iter()
                        .any(|step| step.outcome == StepOutcome::Uncertain {})
                {
                    return true;
                }
                // Same authentic bytes, a different ETag.
                meta.set_raw(&authority, &meta.raw(&authority).unwrap());
                false
            },
        );
        refused_before_send(&f, at, "reader_enrollment_stale");
    }

    /// The final pre-send authority read itself: the pin lease expiring
    /// while it blocks, or the authority store failing it, refuses the
    /// recorded create with its own sanitized code; nothing is sent.
    #[test]
    fn dd009_a_final_authority_read_outlived_by_the_lease_or_failing_never_sends() {
        let at = managed_create_index();
        for (case, code) in [
            ("unavailable", "writer_authority_unavailable"),
            ("expired", "reader_evidence_unproven"),
        ] {
            let f = Managed::new();
            let (memory, id) = (f.w.memory.clone(), f.reader.id.clone());
            let (meta, authority) = (f.meta.clone(), f.authority_name());
            pause_at(&f.meta, Op::Get, &f.authority_name(), move || {
                // Only the read after the create is recorded, unsettled.
                let Ok(journal) = Operations::new(memory.clone(), PREFIX).journal(&id) else {
                    return true;
                };
                if journal.steps.len() != at + 1
                    || !matches!(journal.steps[at].outcome, StepOutcome::Uncertain {})
                {
                    return true;
                }
                match case {
                    // Valid when checked before the read, expired after it.
                    "expired" => aca::advance_clock_for_test(60_000),
                    _ => meta.fault(Op::Get, &authority, Fault::Refuse, 0, 8),
                }
                false
            });
            refused_before_send(&f, at, code);
        }
    }

    #[test]
    fn dd009_enrollment_binding_is_recorded_fence_held_after_the_claim() {
        let f = Managed::new();
        let evidence = f.evidence();
        let loaded = f.w.ops.load(&f.reader.id).unwrap();
        assert!(
            aca::evidence::Binding::for_reader(
                &f.w.ops,
                &f.w.objects,
                &loaded.intent,
                ATTEMPT,
                Some(&f.port),
            )
            .is_ok()
        );
        let (control, calls) = (f.w.memory.raw(CONTROL), f.arm.calls());
        let name = f.enrollment_name();
        let memory = f.w.memory.clone();
        let id = f.reader.id.clone();
        let saved_control = control.clone();
        f.w.memory.hook(Op::Put, &name, move || {
            let ops = Operations::new(memory.clone(), PREFIX);
            let journal = ops.journal(&id).unwrap();
            assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
            ops.holds(
                &id,
                &Fence {
                    attempt: ATTEMPT.into(),
                    epoch: journal.fence,
                },
            )
            .unwrap();
            assert!(journal.steps.is_empty());
            assert_eq!(memory.raw(CONTROL), saved_control);
        });
        f.w.memory.fault(Op::Put, &name, Fault::After, 0, 1);
        f.w.memory
            .fault(Op::Put, "generation.json", Fault::Refuse, 0, 1);
        let done = attempt(
            &f.w,
            (&full(), &evidence),
            &f.arm,
            &f.reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "operation_store_unavailable");
        assert_eq!((f.w.memory.raw(CONTROL), f.arm.calls()), (control, calls));
        let bytes = f.w.memory.raw(&name).unwrap();
        let record: Value = serde_json::from_slice(&bytes).unwrap();
        let mut expected = serde_json::to_value(f.verified.binding()).unwrap();
        expected["schema"] = json!("vlite.reader-enrollment-binding/1");
        expected["operation_id"] = json!(f.reader.id);
        assert_eq!(record, expected);
        assert_eq!(
            f.w.ops.journal(&f.reader.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
        let done = attempt(
            &f.w,
            (&full(), &evidence),
            &f.arm,
            &f.reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(f.w.memory.raw(&name), Some(bytes));

        let (w, arm, reader) = setup();
        let evidence = reader.evidence(observer(&arm, &Log::default()));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert!(
            !w.memory
                .names()
                .iter()
                .any(|name| name.ends_with("/enrollment.json"))
        );

        let f = Managed::new();
        let (memory, id) = (f.w.memory.clone(), f.reader.id.clone());
        pause_at(
            &f.w.memory,
            Op::Get,
            &format!("{id}/journal.json"),
            move || {
                let ops = Operations::new(memory.clone(), PREFIX);
                let journal = ops.journal(&id).unwrap();
                if journal.attempt.as_deref() != Some(ATTEMPT) {
                    return true;
                }
                let stopped = crate::server::tenant_provisioning::ActuatorStopped::proven_for_test(
                    ATTEMPT,
                    journal.fence,
                );
                ops.claim(&id, "attempt-b", Some(&stopped)).unwrap();
                false
            },
        );
        let control = f.w.memory.raw(CONTROL);
        let calls = f.arm.calls();
        let done = attempt(
            &f.w,
            (&full(), &f.evidence()),
            &f.arm,
            &f.reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "actuator_fence_stale");
        assert!(f.w.memory.raw(&f.enrollment_name()).is_none());
        assert_eq!((f.w.memory.raw(CONTROL), f.arm.calls()), (control, calls));
    }

    #[test]
    fn historical_enrollment_is_read_only_and_requires_the_original_versions() {
        let f = Managed::new();
        let ops = &f.w.ops;
        let id = &f.reader.id;
        let loaded = ops.load(id).unwrap();
        let stored = archive_target::for_reader(ops, &loaded.intent).unwrap();
        let resolved = reader_inputs::resolve_dd009(
            &loaded,
            &stored.writer_apps,
            Some(&stored.archive),
            stored.approval.as_ref(),
            &f.verified,
        )
        .unwrap();
        let binding = reader_inputs::Materialization::of(ops, id, &resolved);
        let fence = ops.claim(id, ATTEMPT, None).unwrap();
        binding.record_enrollment(ops, &fence, &f.verified).unwrap();
        binding.record(ops, &fence).unwrap();
        let name = f.enrollment_name();
        let witness = ops.name(id, "reader-enrollment.json");
        let memory = &f.w.memory;
        let resume = || binding.confirm_enrollment(ops, &f.verified, None);
        assert!(resume().is_err());
        assert!(memory.raw(&witness).is_none());
        memory.fault(Op::Put, &witness, Fault::After, 0, 1);
        binding
            .confirm_enrollment(ops, &f.verified, Some(&fence))
            .unwrap();
        resume().unwrap();
        let saved = memory.raw(&witness).unwrap();
        for (during, _) in binding.objects() {
            let replace = memory.clone();
            let key = witness.clone();
            memory.hook(Op::Get, &during, move || {
                replace.set_raw(&key, &replace.raw(&key).unwrap());
            });
            assert!(resume().is_err(), "witness replaced during {during}");
        }
        memory.remove(&witness);
        let replace = memory.clone();
        let key = witness.clone();
        memory.hook(Op::Get, &witness, move || {
            replace.set_raw(&key, &replace.raw(&key).unwrap());
        });
        assert!(
            binding
                .confirm_enrollment(ops, &f.verified, Some(&fence))
                .is_err(),
            "a direct create must read back its own version"
        );
        let replace = memory.clone();
        let op = id.clone();
        let epoch = fence.epoch;
        memory.hook(Op::Get, &binding.objects()[1].0, move || {
            let stopped = ActuatorStopped::proven_for_test(ATTEMPT, epoch);
            Operations::new(replace, PREFIX)
                .claim(&op, "attempt-b", Some(&stopped))
                .unwrap();
        });
        assert_eq!(
            binding
                .confirm_enrollment(ops, &f.verified, Some(&fence))
                .unwrap_err()
                .code,
            "actuator_fence_stale"
        );
        memory.remove(&witness);
        assert_eq!(
            binding
                .confirm_enrollment(ops, &f.verified, Some(&fence))
                .unwrap_err()
                .code,
            "actuator_fence_stale"
        );
        assert!(memory.raw(&witness).is_none());
        memory.set_raw(&witness, &saved);
        for (key, original) in binding.objects() {
            memory.remove(&key);
            assert!(resume().is_err());
            assert!(memory.raw(&key).is_none());
            memory.set_raw(&key, original);
        }
        for field in [
            "schema",
            "operation_id",
            "authority_revision",
            "authority_etag",
            "enrollment_etag",
            "enrollment_sha256",
        ] {
            let mut changed: Value = serde_json::from_slice(&saved).unwrap();
            changed[field] = json!("f".repeat(32));
            let bytes = serde_json::to_vec(&changed).unwrap();
            memory.set_raw(&witness, &bytes);
            assert!(resume().is_err(), "{field}");
            assert_eq!(memory.raw(&witness).unwrap(), bytes);
        }
        memory.set_raw(&witness, b"{");
        assert!(resume().is_err());
        memory.set_raw(&witness, &saved);
        resume().unwrap();
        let replace = memory.clone();
        let key = name.clone();
        memory.hook(Op::Get, &witness, move || {
            replace.set_raw(&key, &replace.raw(&key).unwrap());
        });
        assert!(resume().is_err(), "enrollment replaced during witness read");
        assert!(resume().is_err(), "same bytes under another version");
        let original = memory.raw(&name).unwrap();
        memory.remove(&name);
        assert!(resume().is_err());
        assert!(memory.raw(&name).is_none());
        for field in ["claim", "first_head"] {
            let mut changed: Value = serde_json::from_slice(&original).unwrap();
            changed[field]["etag"] = json!("different");
            let bytes = serde_json::to_vec(&changed).unwrap();
            memory.set_raw(&name, &bytes);
            let mut other: Value = serde_json::from_slice(&saved).unwrap();
            other["enrollment_etag"] = json!(ops.get(&name).unwrap().unwrap().1);
            other["enrollment_sha256"] = json!(sha256_hex(&bytes));
            memory.set_raw(&witness, &serde_json::to_vec(&other).unwrap());
            assert!(resume().is_err(), "{field}");
        }
    }

    type StoreCalls = Vec<(Op, String, String)>;

    struct RecordingStore {
        memory: Arc<Memory>,
        calls: std::sync::Mutex<StoreCalls>,
    }

    impl RecordingStore {
        fn record(&self, op: Op, name: &str, arguments: String) {
            self.calls
                .lock()
                .unwrap()
                .push((op, name.into(), arguments));
        }

        fn take(&self) -> StoreCalls {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }
    }

    impl crate::server::cloud_backup::ObjectStore for RecordingStore {
        fn get(
            &self,
            name: &str,
            max: u64,
        ) -> Result<crate::server::cloud_backup::Blob, StoreError> {
            self.record(Op::Get, name, max.to_string());
            self.memory.get(name, max)
        }

        fn download(
            &self,
            name: &str,
            out: &mut dyn std::io::Write,
            max: u64,
        ) -> Result<u64, StoreError> {
            self.record(Op::Get, name, format!("download {max}"));
            self.memory.download(name, out, max)
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            let condition = match &cond {
                Cond::Create => "create",
                Cond::Match(etag) => etag,
            };
            self.record(Op::Put, name, format!("{condition} {bytes:?}"));
            self.memory.put(name, bytes, cond)
        }

        fn put_file(
            &self,
            name: &str,
            path: &std::path::Path,
            cond: Cond<'_>,
        ) -> Result<String, StoreError> {
            let bytes = std::fs::read(path).unwrap();
            self.put(name, &bytes, cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            self.record(Op::Delete, name, String::new());
            self.memory.delete(name)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            self.record(Op::List, prefix, String::new());
            self.memory.list(prefix)
        }
    }

    fn recording(w: &World) -> (Arc<RecordingStore>, Objects, Operations) {
        let store = Arc::new(RecordingStore {
            memory: w.memory.clone(),
            calls: std::sync::Mutex::new(Vec::new()),
        });
        (
            store.clone(),
            Objects::new(store.clone(), CONTROL),
            Operations::new(store, PREFIX),
        )
    }

    #[test]
    fn dd009_managed_change_never_reaches_ordinary_resolve_the_adapter_or_a_claim() {
        for missing_port in [false, true] {
            let (w, arm, reader) = dd009_setup(true);
            let evidence = if missing_port {
                Evidence::none()
            } else {
                reader.evidence(observer(&arm, &Log::default()))
            };
            let before: Vec<_> = w
                .memory
                .names()
                .into_iter()
                .map(|name| (name.clone(), w.memory.raw(&name)))
                .collect();
            let (store, objects, ops) = recording(&w);
            let adapted = std::cell::Cell::new(0);
            let adapter =
                |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                    adapted.set(adapted.get() + 1);
                    Ok(Box::new(arm.clone()))
                };
            reader_inputs::RESOLVE_CALLS.set(0);
            let done = work_readers(
                &objects,
                &ops,
                &full(),
                &evidence,
                &adapter,
                &reader.id,
                ATTEMPT,
                NOW,
            )
            .unwrap();
            refused(&done, Outcome::Blocked, "reader_enrollment_unproven");
            assert_eq!(
                done.error.unwrap().message,
                "the strict enrollment verifier is not available; nothing was claimed"
            );
            assert_eq!(reader_inputs::RESOLVE_CALLS.get(), 0);
            assert_eq!(adapted.get(), 0);
            let calls = store.take();
            assert_eq!(
                calls
                    .iter()
                    .filter(|(op, name, _)| *op == Op::Get && name == CONTROL)
                    .count(),
                1
            );
            assert!(
                calls
                    .iter()
                    .all(|(op, _, _)| matches!(op, Op::Get | Op::List))
            );
            assert_eq!(w.ops.journal(&reader.id).unwrap().attempt, None);
            let after: Vec<_> = w
                .memory
                .names()
                .into_iter()
                .map(|name| (name.clone(), w.memory.raw(&name)))
                .collect();
            assert_eq!(after, before);
        }
    }

    #[test]
    fn dd009_legacy_reader_change_is_byte_for_byte_unchanged() {
        let (w, arm, reader) = dd009_setup(false);
        let arm_calls = arm.calls();
        let (store, objects, ops) = recording(&w);
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                panic!("legacy production refusal must precede adapter construction")
            };
        for proofs in [Proofs::default(), full()] {
            let run = || {
                work_readers(
                    &objects,
                    &ops,
                    &proofs,
                    &Evidence::none(),
                    &adapter,
                    &reader.id,
                    ATTEMPT,
                    NOW,
                )
                .unwrap()
            };
            let baseline = reader_inputs::with_legacy_classifier(run);
            let expected_calls = store.take();
            let actual = run();
            let calls = store.take();
            assert_eq!(actual.outcome, baseline.outcome);
            let error = actual.error.unwrap();
            let expected = baseline.error.unwrap();
            assert_eq!(
                (error.status, error.code, error.message),
                (expected.status, expected.code, expected.message)
            );
            assert_eq!(calls, expected_calls);
            assert_eq!(
                calls
                    .iter()
                    .filter(|(op, name, _)| *op == Op::Get && name == CONTROL)
                    .count(),
                1
            );
        }
        assert_eq!(arm.calls(), arm_calls);
    }

    #[test]
    fn dd009_evidence_binding_dispatches_like_the_worker() {
        for managed in [false, true] {
            let (w, _, reader) = dd009_setup(managed);
            let loaded = w.ops.load(&reader.id).unwrap();
            aca::evidence::tests::assert_dd009_binding_dispatch(
                &w.ops,
                &w.objects,
                &loaded.intent,
                ATTEMPT,
                managed,
            );
        }
    }

    fn collected(
        w: &World,
        reader: &Reader,
        arm: &FakeArm,
        completeness: Rc<std::cell::Cell<aca::evidence::Completeness>>,
    ) -> Evidence {
        collected_with(w, reader, arm, completeness, None)
    }

    /// `collected`, binding a Managed reader through its `coordination`.
    fn collected_with(
        w: &World,
        reader: &Reader,
        arm: &FakeArm,
        completeness: Rc<std::cell::Cell<aca::evidence::Completeness>>,
        coordination: Option<&crate::server::cloud_backup::Sets>,
    ) -> Evidence {
        use aca::evidence::{self, PlatformFleet, Request};
        use evidence::tests::{
            FleetReads, Permissions, ServingReads, access, recorded, serving, subject,
        };
        let loaded = w.ops.load(&reader.id).unwrap();
        let binding = evidence::Binding::for_reader(
            &w.ops,
            &w.objects,
            &loaded.intent,
            ATTEMPT,
            coordination,
        )
        .unwrap();
        let fleet_arm = arm.clone();
        let state_arm = arm.clone();
        let fleet_app = reader.app.clone();
        let state_app = reader.app.clone();
        Evidence::collect(
            &binding,
            &Permissions(|r: &Request| Ok(recorded(r, access()))),
            Box::new(FleetReads(move |r: &Request| {
                let observed = fleet_arm.read(&fleet_app).unwrap().unwrap();
                let Revisions::Complete(revisions) = observed.revisions else {
                    return Err(conflict(
                        "recording_incomplete",
                        "the recording has no revision inventory",
                    ));
                };
                let revision = revisions.iter().find(|r| r.active).unwrap().name.clone();
                Ok(recorded(
                    r,
                    PlatformFleet {
                        target_generation: 1,
                        subject: subject(),
                        app: fleet_app.clone(),
                        config_digest: observed.config_digest,
                        delivery_generation: 1,
                        revisions,
                        replicas: vec![("replica-0".into(), revision)],
                    },
                ))
            })),
            Box::new(ServingReads(move |r: &Request, _: &PlatformFleet| {
                let revision = active(&state_arm, &state_app).unwrap();
                let mut state = serving(&state_app, &revision);
                state.replicas[0].bound_ms = 30_000;
                let mut read = recorded(r, state);
                read.completeness = completeness.get();
                Ok(read)
            })),
            None,
        )
        .unwrap()
    }

    #[test]
    fn authenticated_collectors_recover_without_redispatch_or_fabricating_a_fleet() {
        use aca::evidence::Completeness;
        let (w, arm, reader) = setup();
        let completeness = Rc::new(std::cell::Cell::new(Completeness::Partial));
        let evidence = collected(&w, &reader, &arm, completeness.clone());
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "reader_evidence_unproven");
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert_eq!(
            w.ops.journal(&reader.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
        let calls = arm.calls();
        assert!(active(&arm, &reader.app).is_some());

        completeness.set(Completeness::Complete);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(done.outcome, Outcome::Applied);
        assert_eq!(arm.calls(), calls);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));

        let next = accept(&w, &reader.tenant, &reader.app, "debug");
        let before = state(&w, &next.id);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &next.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Blocked, "reader_evidence_unproven");
        assert_eq!(arm.calls(), calls);
        assert_eq!(state(&w, &next.id), before);
    }

    fn attempt_with_fresh_evidence(w: &World, arm: &FakeArm, reader: &Reader) -> Attempt {
        use aca::evidence::Completeness;
        let evidence = collected(
            w,
            reader,
            arm,
            Rc::new(std::cell::Cell::new(Completeness::Complete)),
        );
        attempt(
            w,
            (&full(), &evidence),
            arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        )
    }

    #[test]
    fn a_reader_change_rechecks_pin_permission_after_management_reads() {
        for update in [false, true] {
            let (w, arm, reader) = if update {
                let (w, arm, first) = created();
                let change = accept(&w, &first.tenant, &first.app, "debug");
                (w, arm, change)
            } else {
                setup()
            };
            let run = || attempt_with_fresh_evidence(&w, &arm, &reader);
            let calls = arm.calls();
            let route = route_reader(&w, &reader.tenant);
            arm.delay_next_read(60_000);
            let done = run();
            assert_eq!(arm.calls(), calls, "expired permission reached ARM");
            refused(&done, Outcome::Failed, "reader_evidence_unproven");
            assert_eq!(route_reader(&w, &reader.tenant), route);
            assert!(w.ops.terminal(&reader.id).unwrap().is_none());
            assert_eq!(run().outcome, Outcome::Applied);
            assert_eq!(arm.calls(), calls + 1);
        }
    }

    #[test]
    fn an_update_rechecks_pin_permission_through_withdrawal_and_recording() {
        for during_record in [false, true] {
            let (w, arm, first) = created();
            let reader = accept(&w, &first.tenant, &first.app, "debug");
            let calls = arm.calls();
            let journal = w.ops.name(&reader.id, "journal.json");
            let memory = w.memory.clone();
            let mut reserved = false;
            pause_at(&w.memory, Op::Put, CONTROL, move || {
                if !reserved {
                    reserved = true;
                    return true;
                }
                let expire = || aca::advance_clock_for_test(60_000);
                if during_record {
                    memory.hook(Op::Put, &journal, expire);
                } else {
                    expire();
                }
                false
            });
            let run = || attempt_with_fresh_evidence(&w, &arm, &reader);
            let done = run();
            assert_eq!(arm.calls(), calls, "expired update reached ARM");
            refused(&done, Outcome::Failed, "reader_evidence_unproven");
            assert_eq!(route_reader(&w, &reader.tenant), None);
            let journal = w.ops.journal(&reader.id).unwrap();
            assert_eq!(aca::reader_update_dispatched(&journal), during_record);
            assert!(w.ops.terminal(&reader.id).unwrap().is_none());
            if during_record {
                // A recorded request is spent even when refused locally.
                refused(&run(), Outcome::Failed, "cloud_action_failed");
                assert_eq!(arm.calls(), calls);
                assert_eq!(w.ops.journal(&reader.id).unwrap(), journal);
            } else {
                assert_eq!(run().outcome, Outcome::Applied);
                assert_eq!(arm.calls(), calls + 1);
            }
        }
    }

    #[test]
    fn collected_pin_scope_cannot_authorize_another_actuator_attempt() {
        let (w, arm, reader) = setup();
        let evidence = collected(
            &w,
            &reader,
            &arm,
            Rc::new(std::cell::Cell::new(aca::evidence::Completeness::Complete)),
        );
        let before = state(&w, &reader.id);
        let calls = arm.calls();
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "different-attempt",
            &adapted,
        );
        refused(&done, Outcome::Blocked, "reader_evidence_unproven");
        assert_eq!(state(&w, &reader.id), before);
        assert_eq!(arm.calls(), calls);
        assert!(adapted.borrow().is_empty());
    }

    /// F3.3: a scope collected before attempt A's first claim
    /// (generation 1) is not A's once B took over (2) and A took back
    /// (3), though the attempt name, the route and the scope's lease are
    /// all unchanged and the scope was never consumed.
    #[test]
    fn collected_pin_scope_is_bound_to_the_claim_generation_it_preceded() {
        use crate::server::tenant_provisioning::ActuatorStopped;
        use aca::evidence::Completeness;
        let (w, arm, reader) = setup();
        let completeness = Rc::new(std::cell::Cell::new(Completeness::Partial));
        let evidence = collected(&w, &reader, &arm, completeness.clone());
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "reader_evidence_unproven");
        assert_eq!(w.ops.fence_now(&reader.id, ATTEMPT).epoch, 1);
        let stopped = ActuatorStopped::proven_for_test(ATTEMPT, 1);
        assert_eq!(
            w.ops
                .claim(&reader.id, "attempt-b", Some(&stopped))
                .unwrap()
                .epoch,
            2
        );
        let stopped = ActuatorStopped::proven_for_test("attempt-b", 2);
        assert_eq!(
            w.ops
                .claim(&reader.id, ATTEMPT, Some(&stopped))
                .unwrap()
                .epoch,
            3
        );
        completeness.set(Completeness::Complete);
        let before = state(&w, &reader.id);
        let route = route_reader(&w, &reader.tenant);
        let calls = arm.calls();
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "reader_evidence_unproven");
        assert_eq!(state(&w, &reader.id), before);
        assert_eq!(route_reader(&w, &reader.tenant), route);
        assert_eq!(arm.calls(), calls);
        assert!(adapted.borrow().is_empty());
    }

    /// `setup`'s change applied: the tenant owns its reader app, published.
    fn created() -> (World, FakeArm, Reader) {
        let (w, arm, reader) = setup();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(done.outcome, Outcome::Applied);
        (w, arm, reader)
    }

    fn route_reader(w: &World, tenant: &str) -> Option<String> {
        let (snapshot, _) = w.objects.read().unwrap();
        snapshot.record_for(tenant).unwrap().reader.clone()
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn exercise_installed_reader(
        ops: &Operations,
        objects: &Objects,
        memory: &Memory,
        route: Route,
    ) {
        let tenant = &route.tenant;
        let origin = Operations::operation_id("admin-1", "first");
        let app = named(&aca::bound_app_name(&origin, "reader").unwrap());
        let arm = FakeArm::default();
        let submit = |key: &str, max: u32, log: &str| {
            let pair = generated(tenant, &app, log, |spec| {
                spec.encrypted_operation = Some(origin.clone());
                spec.control_object = "control/projection.json".into();
                spec.projection_deployment_id = Some("contoso".into());
                spec.token_secret_ref = "backend-token-g1".into();
                spec.audience.clone_from(&route.audience);
                spec.max_replicas = max;
            });
            let reader = Reader {
                tenant: tenant.clone(),
                app: app.clone(),
                id: Operations::operation_id("admin-1", key),
                profile: pair.profile,
                scaling: pair.scaling,
            };
            let mut approval = reader.approval();
            approval.token_secret_ref = "backend-token-g1".into();
            approval.audience.clone_from(&route.audience);
            approval.key_secret_ref =
                Some(reader_inputs::key_reference(&origin, tenant, &app).unwrap());
            let payload = Payload::SetReaders {
                tenant_id: tenant.clone(),
                fleet: Fleet::Present {
                    min_replicas: 1,
                    max_replicas: max,
                    read_routing: ReadRouting::WriterOnly,
                    reader_profile: approval.reader_profile.clone(),
                    scaling_rule: approval.scaling_rule.clone(),
                },
            };
            let intent = ops
                .accept(
                    "admin-1",
                    key,
                    &payload,
                    &[reader.profile, reader.scaling],
                    NOW,
                )
                .unwrap()
                .intent;
            archive_target::approve_readers(
                ops,
                &archive_target::ApprovalRequest {
                    deployment_id: "contoso".into(),
                    generation: 1,
                    approval,
                },
            )
            .unwrap();
            intent
        };
        let create = submit("first", 2, "info");
        let loaded = ops.load(&origin).unwrap();
        let stored = archive_target::for_reader(ops, &create).unwrap();
        let resolved = reader_inputs::resolve(
            reader_inputs::legacy_for_test(),
            &loaded,
            &stored.writer_apps,
            Some(&stored.archive),
            stored.approval.as_ref(),
        )
        .unwrap();
        let env = resolved
            .profile
            .resources()
            .iter()
            .find(|d| d.resource == ENV)
            .unwrap();
        arm.exists(
            ENV,
            Observed {
                owner: None,
                config_digest: env.config_digest.clone(),
                succeeded: true,
                revisions: Revisions::NotApplicable,
                mounts: false,
            },
        );
        let run_with = |intent: &Intent, adapter: &Adapter<'_>| {
            let port = arm.clone();
            let control = objects.clone();
            let unchanged = route.clone();
            let evidence = Evidence {
                coordination: None,
                scope: Some(Rc::new(PinScope::for_test())),
                observe: Some(Box::new(move |app| {
                    assert_eq!(
                        control.read()?.0.record_for(&unchanged.tenant),
                        Some(&unchanged)
                    );
                    Ok(fleet_for(
                        app,
                        &active(&port, app).unwrap(),
                        0,
                        10000,
                        unchanged.lineage,
                        unchanged.binding_generation,
                    ))
                })),
            };
            let done = work_readers(
                objects,
                ops,
                &full(),
                &evidence,
                adapter,
                &intent.operation_id,
                ATTEMPT,
                NOW,
            )
            .unwrap();
            (done.outcome, done.error.map(|error| error.code))
        };
        let apply = |intent: &Intent| run_with(intent, &|_, _| Ok(Box::new(arm.clone())));
        let published = Route {
            reader: Some(ENDPOINT.into()),
            ..route.clone()
        };
        assert_eq!(apply(&create), (Outcome::Applied, None));
        assert_eq!(
            objects.read().unwrap().0.record_for(tenant),
            Some(&published)
        );
        let scale = submit("scale", 1, "info");
        assert_eq!(
            run_with(&scale, &production_arm(None, None, None)),
            (Outcome::Blocked, Some("update_fence_unproven"))
        );
        arm.refuse_new_updates(true);
        assert_eq!(
            apply(&scale),
            (Outcome::Blocked, Some("update_fence_unproven"))
        );
        assert!(ops.journal(&scale.operation_id).unwrap().attempt.is_none());
        assert_eq!(
            objects.read().unwrap().0.record_for(tenant),
            Some(&published)
        );
        arm.refuse_new_updates(false);
        let binding = reader_inputs::Materialization::of(ops, &origin, &resolved);
        for (name, bytes) in binding.objects() {
            if name.ends_with("/generation.json") {
                for bad in [
                    None,
                    Some(Value::Null),
                    Some(json!("unknown")),
                    Some(json!(scale.operation_id)),
                    Some(json!("f".repeat(32))),
                ] {
                    let mut changed: Value = serde_json::from_slice(bytes).unwrap();
                    if let Some(value) = bad {
                        changed["reader_create_operation"] = value;
                    } else {
                        changed
                            .as_object_mut()
                            .unwrap()
                            .remove("reader_create_operation");
                    }
                    memory.set_raw(&name, &serde_json::to_vec(&changed).unwrap());
                    assert_eq!(apply(&scale).0, Outcome::Blocked);
                    assert!(ops.journal(&scale.operation_id).unwrap().attempt.is_none());
                }
            }
            memory.remove(&name);
            assert_eq!(apply(&scale).0, Outcome::Blocked);
            let mut different: Value = serde_json::from_slice(bytes).unwrap();
            different["tenant_id"] = json!("f".repeat(32));
            memory.set_raw(&name, &serde_json::to_vec(&different).unwrap());
            assert_eq!(apply(&scale).0, Outcome::Blocked);
            memory.set_raw(&name, bytes);
        }
        let approval = format!(
            "{}/reader-approvals/{tenant}/g1/{}-{}.json",
            ops.prefix, resolved.reader_profile, resolved.scaling_rule
        );
        let bytes = memory.raw(&approval).unwrap();
        memory.remove(&approval);
        assert_eq!(apply(&scale).0, Outcome::Blocked);
        memory.set_raw(&approval, &bytes);
        let changed = submit("changed", 1, "debug");
        assert_eq!(apply(&changed).0, Outcome::Blocked);
        let cancelled = submit("cancelled", 1, "info");
        request_cancel(ops, objects, &cancelled, NOW).unwrap();
        assert_eq!(
            apply(&cancelled),
            (Outcome::Blocked, Some("operation_not_provisionable"))
        );
        assert!(ops.journal(&scale.operation_id).unwrap().attempt.is_none());
        assert_eq!(arm.calls(), 1);
        assert_eq!(apply(&scale), (Outcome::Applied, None));
        assert_eq!(
            apply(&scale),
            (Outcome::Blocked, Some("operation_not_provisionable"))
        );
        // The original receipt is no longer the latest lifecycle anchor.
        // A later change still has to verify the actual create.
        let again = submit("again", 2, "info");
        let terminal = ops.name(&origin, "terminal.json");
        let bytes = memory.raw(&terminal).unwrap();
        let mut bad = ops.terminal(&origin).unwrap().unwrap();
        let TerminalOutcome::Succeeded { receipt } = &mut bad.outcome else {
            panic!("expected a successful creation")
        };
        receipt.proof_digest = "0".repeat(64);
        memory.set_raw(&terminal, &serde_json::to_vec(&bad).unwrap());
        assert_eq!(
            apply(&again),
            (Outcome::Blocked, Some("readers_unanchored"))
        );
        memory.set_raw(&terminal, &bytes);
        let journal = ops.name(&origin, "journal.json");
        let bytes = memory.raw(&journal).unwrap();
        let mut bad = ops.journal(&origin).unwrap();
        let creation = bad
            .steps
            .iter_mut()
            .find(|s| s.action.operation == "create-app")
            .unwrap();
        creation.action.request_digest = "0".repeat(64);
        memory.set_raw(&journal, &serde_json::to_vec(&bad).unwrap());
        assert_eq!(
            apply(&again),
            (Outcome::Blocked, Some("readers_unanchored"))
        );
        memory.set_raw(&journal, &bytes);
        assert!(ops.journal(&again.operation_id).unwrap().attempt.is_none());
        assert_eq!(arm.calls(), 2);
        assert_eq!(apply(&again), (Outcome::Applied, None));
        assert_eq!(arm.staged_readers(), std::slice::from_ref(&app));
        assert_eq!(
            objects.read().unwrap().0.record_for(tenant),
            Some(&published)
        );
        let remove = ops
            .accept(
                "admin-1",
                "remove",
                &Payload::SetReaders {
                    tenant_id: tenant.clone(),
                    fleet: Fleet::Absent {},
                },
                &[],
                NOW,
            )
            .unwrap()
            .intent;
        let driver = aca::Driver::new(ops, &arm, &remove, ATTEMPT, None, 1).unwrap();
        driver.reserve_readers(objects, None, NOW).unwrap();
        assert_eq!(
            aca::removal_stop_ids(ops, &remove).unwrap(),
            std::slice::from_ref(&app)
        );
        driver.set_readers(objects, None, None, None, NOW).unwrap();
        assert_eq!(objects.read().unwrap().0.record_for(tenant), Some(&route));
        let sent = arm.sent();
        assert!(sent.iter().all(|call| call.resource == app));
        assert!(matches!(
            sent.iter()
                .map(|call| &call.verb)
                .collect::<Vec<_>>()
                .as_slice(),
            [
                Verb::Put { .. },
                Verb::Update { .. },
                Verb::Update { .. },
                Verb::Stop
            ]
        ));
    }

    #[test]
    fn production_work_refuses_a_named_reader_change_before_the_claim() {
        let (w, arm, reader) = setup();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        // Never auto-selected, so it cannot starve a create.
        assert!(w.work(&full(), &arm, None, ATTEMPT).unwrap().is_none());
        // Named, production consumes the tenant's store-bound archive, the
        // verified create's writer apps and the administrator's stored
        // approval: the inputs resolve, and then, with no qualification
        // proof, preflight refuses; with every preflight proof, the absent
        // production pin scope (ITEM-008) refuses. Before the claim.
        let done = w
            .work(&Proofs::default(), &arm, Some(&reader.id), ATTEMPT)
            .unwrap()
            .unwrap();
        refused(&done, Outcome::Blocked, "qualification_missing");
        let done = w.attempt(&full(), &arm, Some(&reader.id));
        refused(&done, Outcome::Blocked, "pin_scope_unproven");
        assert!(
            done.error
                .as_ref()
                .unwrap()
                .message
                .ends_with("; nothing was claimed")
        );
        assert_eq!(
            (arm.calls(), state(&w, &reader.id)),
            (calls, before.clone())
        );
        // A restarted control plane (fresh store clients) rereads the same
        // approval.
        let restarted = || {
            let adapter =
                |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                    Ok(Box::new(arm.clone()))
                };
            work(
                &Objects::new(w.memory.clone(), CONTROL),
                &Operations::new(w.memory.clone(), PREFIX),
                &full(),
                &adapter,
                Some(&reader.id),
                ATTEMPT,
                NOW,
            )
            .unwrap()
            .unwrap()
        };
        refused(&restarted(), Outcome::Blocked, "pin_scope_unproven");
        // Without the stored approval, nothing else stands in for it.
        w.memory.delete(&reader.approval_object()).unwrap();
        let done = restarted();
        refused(&done, Outcome::Blocked, "reader_approval_unavailable");
        let error = done.error.as_ref().unwrap();
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(error.message.ends_with("; nothing was claimed"));
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
    }

    #[test]
    fn a_reader_change_uses_only_the_tenant_s_store_bound_archive() {
        let (w, arm, reader) = setup();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let name = format!("{PREFIX}/archive-targets/{}/g1.json", reader.tenant);
        let bound = w.memory.raw(&name).unwrap();
        let edited = |edit: fn(&mut Value)| {
            let mut value: Value = serde_json::from_slice(&bound).unwrap();
            edit(&mut value);
            serde_json::to_vec(&value).unwrap()
        };
        let tampered = edited(|v| v["target"]["account"] = json!("otherarchive"));
        // The record's control projection drifted, or was dropped.
        let moved = edited(|v| v["target"]["control_projection"]["container"] = json!("elsewhere"));
        let dropped = edited(|v| {
            v["target"]
                .as_object_mut()
                .unwrap()
                .remove("control_projection");
        });
        let adapted = Adapted::default();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        for (stored, code) in [
            (None, "archive_target_unbound"),
            (Some(&tampered), "archive_target_mismatch"),
            (Some(&moved), "archive_target_mismatch"),
            (Some(&dropped), "archive_target_mismatch"),
        ] {
            w.memory.delete(&name).unwrap();
            if let Some(bytes) = stored {
                w.memory.put(&name, bytes, Cond::Create).unwrap();
            }
            // The production path and the full-evidence path both refuse
            // before the claim: the trusted caller cannot supply an archive.
            let done = w.attempt(&full(), &arm, Some(&reader.id));
            refused(&done, Outcome::Blocked, code);
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            refused(&done, Outcome::Blocked, code);
        }
        assert!(adapted.borrow().is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        // The exact record restored, production consumes it with the stored
        // approval and stops at its first absent evidence, the pin scope.
        w.memory.delete(&name).unwrap();
        w.memory.put(&name, &bound, Cond::Create).unwrap();
        let done = w.attempt(&full(), &arm, Some(&reader.id));
        refused(&done, Outcome::Blocked, "pin_scope_unproven");
    }

    #[test]
    fn a_reader_change_refuses_a_lost_tampered_or_rebound_deployment_link() {
        let (w, arm, reader) = setup();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        // The tenant's create linked its HA deployment at acceptance.
        let name = format!("{PREFIX}/deployment-links/contoso-ha.json");
        let linked = w.memory.raw(&name).unwrap();
        let link: Value = serde_json::from_slice(&linked).unwrap();
        assert_eq!(link["tenant_id"], reader.tenant.as_str());
        let edited = |edit: fn(&mut Value)| {
            let mut value = link.clone();
            edit(&mut value);
            serde_json::to_vec(&value).unwrap()
        };
        let adapted = Adapted::default();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let other = edited(|v| v["tenant_id"] = json!("f".repeat(32)));
        let rebound = edited(|v| v["operation_id"] = json!("0".repeat(32)));
        let digest = edited(|v| v["request_digest"] = json!("0".repeat(64)));
        let schema = edited(|v| v["schema"] = json!("other/1"));
        for (stored, code) in [
            (None, "deployment_link_unbound"),
            (Some(&other), "deployment_link_mismatch"),
            (Some(&rebound), "deployment_link_mismatch"),
            (Some(&digest), "deployment_link_mismatch"),
            (Some(&schema), "operation_state_invalid"),
        ] {
            w.memory.delete(&name).unwrap();
            if let Some(bytes) = stored {
                w.memory.put(&name, bytes, Cond::Create).unwrap();
            }
            let done = w.attempt(&full(), &arm, Some(&reader.id));
            refused(&done, Outcome::Blocked, code);
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            refused(&done, Outcome::Blocked, code);
        }
        assert!(adapted.borrow().is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        // The exact link restored, production consumes the record with the
        // stored approval and stops at its first absent evidence, the pin
        // scope.
        w.memory.delete(&name).unwrap();
        w.memory.put(&name, &linked, Cond::Create).unwrap();
        let done = w.attempt(&full(), &arm, Some(&reader.id));
        refused(&done, Outcome::Blocked, "pin_scope_unproven");
    }

    /// The reader's control target is the tenant's record-bound control
    /// projection, never the archive or the profile's own choice: a change
    /// whose profile names the archive (the former derivation) or a stale
    /// projection refuses before the claim, and an applied change delivers
    /// exactly the record's projection, re-read after a restart.
    #[test]
    fn a_reader_control_target_comes_only_from_the_tenant_s_record() {
        let archive_derived = reader_inputs::ProjectionTarget {
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
        };
        let stale = reader_inputs::ProjectionTarget {
            container: "control-old".into(),
            ..archive_target::tests::projection()
        };
        for projection in [archive_derived, stale] {
            let w = world();
            let arm = FakeArm::default();
            let tenant = activated(&w, &arm);
            let reader = accept_with(&w, &tenant, &reader_app(), "info", |s| {
                s.archive.control_projection = Some(projection)
            });
            let (calls, before) = (arm.calls(), state(&w, &reader.id));
            let (adapted, log) = (Adapted::default(), Log::default());
            let evidence = reader.evidence(observer(&arm, &log));
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            refused(&done, Outcome::Blocked, "reader_projection_mismatch");
            // Production verifies the same record with the stored approval
            // and refuses identically.
            let done = w.attempt(&full(), &arm, Some(&reader.id));
            refused(&done, Outcome::Blocked, "reader_projection_mismatch");
            assert!(adapted.borrow().is_empty());
            assert!(log.borrow().is_empty());
            assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        }
        let (w, _, reader) = created();
        let restarted = Operations::new(w.memory.clone(), PREFIX);
        let record = archive_target::for_tenant(&restarted, &reader.tenant).unwrap();
        assert_eq!(
            record.control_projection,
            Some(archive_target::tests::projection())
        );
        let resolved = reader_inputs::resolve(
            reader_inputs::legacy_for_test(),
            &restarted.load(&reader.id).unwrap(),
            &[writer("contoso")],
            Some(&record),
            Some(&reader.approval()),
        )
        .unwrap();
        let control = resolved
            .files
            .iter()
            .find(|f| f.path.ends_with("/control-target.json"))
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&control.bytes).unwrap(),
            json!({
                "account": "contosoarchive",
                "container": "control-projection",
                "coordination_container": "control-coordination",
                "prefix": "tenants/contoso/",
                "auth": "managed_identity",
                "client_id": READER_CLIENT
            })
        );
    }

    #[test]
    fn missing_evidence_refuses_before_the_claim_the_adapter_and_arm() {
        let (w, arm, reader) = setup();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let without = |edit: fn(&mut Evidence)| {
            let mut evidence = reader.evidence(observer(&arm, &log));
            edit(&mut evidence);
            evidence
        };
        let adapted = Adapted::default();
        // No stored approval: nothing the trusted caller holds stands in.
        let stored = w.memory.raw(&reader.approval_object()).unwrap();
        w.memory.delete(&reader.approval_object()).unwrap();
        let done = attempt(
            &w,
            (&full(), &without(|_| {})),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "reader_approval_unavailable");
        w.memory
            .put(&reader.approval_object(), &stored, Cond::Create)
            .unwrap();
        let cases: Vec<(&str, Proofs, Evidence)> = vec![
            ("qualification_missing", Proofs::default(), without(|_| {})),
            (
                "quota_unproven",
                Proofs {
                    quota: None,
                    ..full()
                },
                without(|_| {}),
            ),
            (
                "budget_unapproved",
                Proofs {
                    budget: None,
                    ..full()
                },
                without(|_| {}),
            ),
            ("pin_scope_unproven", full(), without(|e| e.scope = None)),
            (
                "fleet_observation_unavailable",
                full(),
                without(|e| e.observe = None),
            ),
        ];
        for (code, proofs, evidence) in cases {
            let done = attempt(
                &w,
                (&proofs, &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            refused(&done, Outcome::Blocked, code);
        }
        assert!(adapted.borrow().is_empty());
        // No observation is acquired before the change.
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
    }

    /// The stored approval is the only approval: one that differs from the
    /// resolved inputs, or is bound to another tenant, generation, create
    /// or pair, or is malformed, refuses on the production and the
    /// full-evidence path alike, before the claim, the adapter and ARM.
    #[test]
    fn a_stored_approval_that_differs_refuses_before_the_claim_on_every_path() {
        let (w, arm, reader) = setup();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let adapted = Adapted::default();
        type Edit = fn(&mut Value);
        let cases: [(&str, Edit); 9] = [
            ("reader_profile_unapproved", |v| {
                v["approval"]["endpoint"] = json!("https://other.internal")
            }),
            ("reader_profile_unapproved", |v| {
                v["approval"]["token_secret_ref"] = json!("other")
            }),
            ("reader_approval_mismatch", |v| {
                v["approval"]["reader_profile"] = json!(sha256_hex(b"other"))
            }),
            ("reader_approval_mismatch", |v| {
                v["approval"]["tenant_id"] = json!("f".repeat(32))
            }),
            ("reader_approval_mismatch", |v| v["generation"] = json!(2)),
            ("reader_approval_mismatch", |v| {
                v["create_operation_id"] = json!("0".repeat(32))
            }),
            ("reader_approval_mismatch", |v| {
                v["deployment_id"] = json!("other-ha")
            }),
            ("operation_state_invalid", |v| {
                v["schema"] = json!("other/1")
            }),
            ("operation_state_invalid", |v| v["extra"] = json!(true)),
        ];
        for (code, edit) in cases {
            let original = reader.tamper_approval(&w, edit);
            let done = w.attempt(&full(), &arm, Some(&reader.id));
            refused(&done, Outcome::Blocked, code);
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            refused(&done, Outcome::Blocked, code);
            w.memory.delete(&reader.approval_object()).unwrap();
            w.memory
                .put(&reader.approval_object(), &original, Cond::Create)
                .unwrap();
        }
        assert!(adapted.borrow().is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        // Restored, the same change applies on the full-evidence path.
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
    }

    /// The writer apps compared with the plan are the verified create's,
    /// never the caller's: valid writer IDs that are not the tenant's
    /// anchored writers refuse before the claim, not stranded after it.
    #[test]
    fn only_the_verified_create_s_writer_apps_match_the_plan() {
        let (w, _arm, reader) = setup();
        let stored = archive_target::for_reader(&w.ops, &w.ops.load(&reader.id).unwrap().intent)
            .unwrap()
            .writer_apps;
        assert_eq!(stored, vec![writer("contoso")]);
        let loaded = w.ops.load(&reader.id).unwrap();
        let check = |apps: &[String]| {
            anchored(
                &w.ops,
                &w.objects,
                &loaded,
                apps,
                &reader_app(),
                ENDPOINT,
                None,
            )
            .map(|_| ())
        };
        check(&stored).unwrap();
        // ARM IDs compare case-insensitively.
        check(&[writer("contoso").to_ascii_uppercase()]).unwrap();
        for apps in [
            vec![named("other-writer")],
            vec![writer("contoso"), named("other-writer")],
            vec![writer("contoso"), reader_app()],
        ] {
            assert_eq!(check(&apps).unwrap_err().code, "reader_anchor_mismatch");
        }
    }
    #[test]
    fn an_eligible_create_observes_its_fleet_only_after_the_change() {
        let (w, arm, reader) = setup();
        let calls = arm.calls();
        // Nothing to observe before the change: the app does not exist.
        assert_eq!(active(&arm, &reader.app), None);
        let adapted = Adapted::default();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
        // One adapter, for exactly the retained bodies.
        assert_eq!(*adapted.borrow(), vec![reader.bodies()]);
        // One PUT, to the reader app; nothing targets the writer.
        let sent = arm.sent().split_off(calls);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].resource, reader_app());
        assert!(matches!(sent[0].verb, Verb::Put { .. }));
        // Observed once, after that PUT, of the revision it created.
        assert_eq!(*log.borrow(), vec![calls + 1]);
        assert_eq!(
            active(&arm, &reader.app),
            Some(format!("rev-{}", calls + 1))
        );
        // Sealed succeeded and released; the route publishes the endpoint
        // and still routes reads to the writer.
        assert!(matches!(
            w.ops.terminal(&reader.id).unwrap(),
            Some(Terminal {
                outcome: TerminalOutcome::Succeeded { .. },
                ..
            })
        ));
        let (snapshot, _) = w.objects.read().unwrap();
        let route = snapshot.record_for(&reader.tenant).unwrap();
        assert_eq!(route.reader.as_deref(), Some(ENDPOINT));
        assert_eq!(route.read_routing, ReadRouting::WriterOnly);
        assert!(holds(&snapshot, &w.ops.load(&reader.id).unwrap().intent).is_none());
        // No second attempt: the change has ended.
        let again = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        refused(&again, Outcome::Blocked, "operation_not_provisionable");
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(adapted.borrow().len(), 1);
        assert_eq!(log.borrow().len(), 1);
    }

    #[test]
    fn an_update_observes_the_revision_it_created_after_its_put() {
        let (w, arm, first) = created();
        let staged = arm.staged_readers();
        let old = active(&arm, &first.app).unwrap();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        let calls = arm.calls();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
        let sent = arm.sent().split_off(calls);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].resource, reader_app());
        let new = active(&arm, &reader.app).unwrap();
        assert_ne!(new, old);
        assert_eq!(arm.staged_readers(), staged);
        assert_eq!(*log.borrow(), vec![calls + 1]);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn a_fleet_observed_before_the_update_never_publishes() {
        let (w, arm, first) = created();
        // A snapshot of the fleet as it ran before the change.
        let old = active(&arm, &first.app).unwrap();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        let calls = arm.calls();
        let stale: Observer = Box::new(move |app: &str| Ok(fleet(app, &old)));
        let evidence = reader.evidence(stale);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "replica_ineligible");
        // The update ran (with the endpoint withdrawn first); nothing was
        // published or sealed, and the change stays claimed.
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        assert_eq!(
            w.ops.journal(&reader.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
    }

    #[test]
    fn an_observation_error_after_the_change_publishes_nothing_and_stays_claimed() {
        let (w, arm, reader) = setup();
        let calls = arm.calls();
        let log = Log::default();
        let failing: Observer = {
            let log = log.clone();
            let arm = arm.clone();
            Box::new(move |_: &str| {
                log.borrow_mut().push(arm.calls());
                Err(conflict("fleet_unobservable", "the fleet source failed"))
            })
        };
        let evidence = reader.evidence(failing);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "fleet_unobservable");
        assert_eq!(*log.borrow(), vec![calls + 1]);
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        // No takeover by another attempt.
        let other = reader.evidence(observer(&arm, &log));
        let again = attempt(
            &w,
            (&full(), &other),
            &arm,
            &reader.id,
            "worker-2",
            &Adapted::default(),
        );
        refused(&again, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(w.ops.journal(&reader.id).unwrap(), journal);
    }

    #[test]
    fn a_profile_naming_another_reader_app_is_refused_before_the_claim() {
        let (w, arm, first) = created();
        // Same endpoint, a different app than the one the tenant owns.
        let reader = accept(&w, &first.tenant, &named("contoso-reader2"), "info");
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let control = w.memory.raw(CONTROL);
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "reader_app_mismatch");
        assert!(adapted.borrow().is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert_eq!(w.memory.raw(CONTROL), control);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn an_uncertain_reader_dispatch_stays_claimed_and_unknown() {
        let (w, arm, reader) = setup();
        let calls = arm.calls();
        arm.script(Begin::Unknown);
        let adapted = Adapted::default();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(
            journal
                .steps
                .iter()
                .any(|step| step.outcome == StepOutcome::Uncertain {})
        );
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        assert_eq!(route_reader(&w, &reader.tenant), None);
        // Nothing was observed: the change is not known to have run.
        assert!(log.borrow().is_empty());
        // No takeover and no retry by another attempt.
        let control = w.memory.raw(CONTROL);
        let again = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        refused(&again, Outcome::Blocked, "actuator_fence_unproven");
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(w.ops.journal(&reader.id).unwrap(), journal);
        assert_eq!(w.memory.raw(CONTROL), control);
    }

    #[test]
    fn a_reader_update_the_adapter_cannot_make_is_refused_before_the_claim() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        arm.refuse_new_updates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "update_fence_unproven");
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            message.ends_with("; nothing was claimed, recorded or reserved"),
            "{message}"
        );
        // Nothing claimed, reserved, withdrawn, journaled or observed; the
        // endpoint stays published, so another attempt is not fenced out.
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert!(log.borrow().is_empty());
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        // Once the adapter can update, the same change applies.
        arm.refuse_new_updates(false);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn an_uncertain_reader_update_stays_unknown_when_new_updates_are_unproven() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        let calls = arm.calls();
        arm.script(Begin::Unknown);
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        assert_eq!(arm.calls(), calls + 1);
        // The adapter now refuses new updates; the claimed attempt resumes
        // past the pre-claim gate and its uncertain update is never
        // reported safe, refused as new, or dispatched again.
        arm.refuse_new_updates(true);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        assert_eq!(arm.calls(), calls + 1);
        assert!(
            w.ops
                .journal(&reader.id)
                .unwrap()
                .steps
                .iter()
                .any(|step| step.outcome == StepOutcome::Uncertain {})
        );
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn a_reader_create_the_adapter_cannot_make_is_refused_before_the_claim() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        arm.refuse_new_creates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "create_primitive_unproven");
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            message.ends_with("; nothing was claimed, recorded or reserved"),
            "{message}"
        );
        // The adapter was built (it sends nothing), then no port call, no
        // claim, journal, materialization record, reservation or route.
        assert_eq!(adapted.borrow().len(), 1);
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        let journal = w.ops.journal(&reader.id).unwrap();
        assert!(journal.attempt.is_none() && journal.steps.is_empty());
        assert_eq!(recorded(&w, &objects), vec![None, None]);
        assert!(log.borrow().is_empty());
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        // Gated by the plan's action: an adapter refusing only new updates
        // still creates, and another attempt is not fenced out.
        arm.refuse_new_creates(false);
        arm.refuse_new_updates(true);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    /// What a pre-claim refusal must say when this attempt already holds
    /// the claim (a claim with no journaled step yet): it made no new one,
    /// and the one it holds stands.
    fn no_new_claim(done: &Attempt) {
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            message.contains("no new claim was made; this attempt's existing claim stands")
                && !message.contains("nothing was claimed"),
            "{message}"
        );
    }

    #[test]
    fn a_same_attempt_claim_without_a_step_is_refused_without_a_new_claim() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        w.ops.claim(&reader.id, ATTEMPT, None).unwrap();
        arm.refuse_new_creates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let adapted = Adapted::default();
        // Each pre-claim refusal that names the claim, for the same attempt.
        let done = w
            .work(&full(), &arm, Some(&reader.id), ATTEMPT)
            .unwrap()
            .unwrap();
        refused(&done, Outcome::Blocked, "pin_scope_unproven");
        no_new_claim(&done);
        let mut evidence = reader.evidence(observer(&arm, &log));
        evidence.observe = None;
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "fleet_observation_unavailable");
        no_new_claim(&done);
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "create_primitive_unproven");
        no_new_claim(&done);
        assert!(
            done.error
                .unwrap()
                .message
                .ends_with("this run recorded, reserved and dispatched nothing")
        );
        // The claim stands unchanged; nothing else moved.
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(journal.steps.is_empty());
        assert_eq!(recorded(&w, &objects), vec![None, None]);
        assert!(log.borrow().is_empty());
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        // Another attempt is still fenced first, unaffected.
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        // Once the adapter can create, the holder proceeds on its claim.
        arm.refuse_new_creates(false);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
    }

    #[test]
    fn a_same_attempt_claimed_update_is_refused_without_a_new_claim() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        w.ops.claim(&reader.id, ATTEMPT, None).unwrap();
        arm.refuse_new_updates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Blocked, "update_fence_unproven");
        no_new_claim(&done);
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert_eq!(
            w.ops.journal(&reader.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn an_update_plan_is_not_gated_on_new_creates() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        arm.refuse_new_creates(true);
        let calls = arm.calls();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
    }

    #[test]
    fn a_journaled_reader_create_handle_is_recovered_when_new_creates_are_unproven() {
        let (w, arm, reader) = setup();
        let calls = arm.calls();
        arm.script(Begin::Pending);
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        assert_eq!(arm.calls(), calls + 1);
        // The create's handle is persisted; its effect lands later, while
        // the adapter can no longer make a new create.
        arm.complete_last();
        arm.refuse_new_creates(true);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        // Polled and read back, never sent again.
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(arm.staged_readers().len(), 1);
        assert_eq!(*log.borrow(), vec![calls + 1]);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn an_uncertain_reader_create_stays_unknown_when_new_creates_are_unproven() {
        let (w, arm, reader) = setup();
        let calls = arm.calls();
        arm.script(Begin::Unknown);
        let log = Log::default();
        let adapted = Adapted::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        let journal = w.ops.journal(&reader.id).unwrap();
        arm.refuse_new_creates(true);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        // Never reported refused or safe, never sent again.
        refused(&done, Outcome::Unknown, "cloud_outcome_unknown");
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(arm.staged_readers().len(), 1);
        assert_eq!(w.ops.journal(&reader.id).unwrap(), journal);
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(log.borrow().is_empty());
    }

    /// Runs `reader`'s change once with every new action available and its
    /// reservation's control write refused (as a crash between the plan
    /// and the reservation would leave it): this attempt holds the claim,
    /// its materialization is recorded and only its read-only plan step is
    /// journaled, settled; nothing was reserved, withdrawn or dispatched.
    fn planned_unreserved(w: &World, arm: &FakeArm, reader: &Reader, evidence: &Evidence) {
        let (calls, route) = (arm.calls(), route_reader(w, &reader.tenant));
        w.memory.fault(Op::Put, CONTROL, Fault::Refuse, 0, 1);
        let done = attempt(
            w,
            (&full(), evidence),
            arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_ne!(done.outcome, Outcome::Applied);
        assert_eq!(arm.calls(), calls);
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(read_only(&journal.steps) && journal.steps.len() == 1);
        assert!(reservation(w, reader).is_none());
        assert_eq!(route_reader(w, &reader.tenant), route);
    }

    /// Every step is a settled read-only verify with no cloud handle.
    fn read_only(steps: &[Step]) -> bool {
        steps.iter().all(|step| {
            step.action.operation == "verify"
                && !step.action.destructive
                && step.arm_operation.is_none()
                && matches!(step.outcome, StepOutcome::Settled { .. })
        })
    }

    fn reservation(w: &World, reader: &Reader) -> Option<Slot> {
        let (snapshot, _) = w.objects.read().unwrap();
        holds(&snapshot, &w.ops.load(&reader.id).unwrap().intent).cloned()
    }

    /// What a pre-claim refusal over a same-attempt, verify-only history
    /// must say: no new claim, the earlier read-only steps (and whatever
    /// earlier runs recorded, reserved or withdrew) stand, and this run
    /// changed nothing; never that the change's state is unchanged.
    fn verify_only(done: &Attempt) {
        no_new_claim(done);
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            message.contains("only settled read-only verifies")
                && message
                    .ends_with("this run recorded, reserved, withdrew and dispatched nothing")
                && !message.contains("unchanged"),
            "{message}"
        );
    }

    #[test]
    fn a_same_attempt_verify_only_create_is_refused_before_reserving() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        planned_unreserved(&w, &arm, &reader, &evidence);
        let materialized = recorded(&w, &objects);
        assert!(materialized.iter().all(Option::is_some));
        arm.refuse_new_creates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "create_primitive_unproven");
        verify_only(&done);
        // Refused before the driver: no journal write, reservation, route
        // change, observation or port call.
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert_eq!(recorded(&w, &objects), materialized);
        assert!(reservation(&w, &reader).is_none());
        assert!(log.borrow().is_empty());
        assert_eq!(route_reader(&w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        // Another attempt is still fenced first, unaffected.
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        refused(&done, Outcome::Blocked, "actuator_fence_unproven");
        // Once the adapter can create, the holder resumes on its plan.
        arm.refuse_new_creates(false);
        let staged = arm.staged_readers().len();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(arm.staged_readers().len(), staged + 1);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn a_same_attempt_verify_only_update_is_refused_before_reserving() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        planned_unreserved(&w, &arm, &reader, &evidence);
        arm.refuse_new_updates(true);
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "update_fence_unproven");
        verify_only(&done);
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert!(reservation(&w, &reader).is_none());
        assert!(log.borrow().is_empty());
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        arm.refuse_new_updates(false);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn a_reserved_verify_only_update_is_refused_without_a_new_claim() {
        let (w, arm, first) = created();
        let reader = accept(&w, &first.tenant, &reader_app(), "debug");
        let live = arm.read(&reader_app()).unwrap().unwrap();
        // The app mounts storage: the update is refused after the plan, the
        // reservation and the environment's verify, unrecorded and before
        // any withdrawal.
        arm.exists(
            &reader_app(),
            Observed {
                mounts: true,
                ..live.clone()
            },
        );
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let calls = arm.calls();
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Failed, "reader_storage_unproven");
        let journal = w.ops.journal(&reader.id).unwrap();
        assert!(read_only(&journal.steps) && journal.steps.len() == 2);
        assert!(reservation(&w, &reader).is_some());
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
        arm.exists(&reader_app(), live);
        arm.refuse_new_updates(true);
        let before = state(&w, &reader.id);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "update_fence_unproven");
        verify_only(&done);
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
        assert!(log.borrow().is_empty());
        arm.refuse_new_updates(false);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(arm.calls(), calls + 1);
    }

    #[test]
    fn an_uncertain_verify_is_not_refused_as_a_new_action() {
        let (w, arm, reader) = setup();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        planned_unreserved(&w, &arm, &reader, &evidence);
        // The plan step's outcome is unknown (its settle was lost).
        let name = format!("{PREFIX}/operations/{}/journal.json", reader.id);
        let mut journal: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
        journal["steps"][0]["outcome"] = serde_json::json!({ "state": "uncertain" });
        w.memory
            .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
        assert_eq!(
            w.ops.journal(&reader.id).unwrap().steps[0].outcome,
            StepOutcome::Uncertain {}
        );
        arm.refuse_new_creates(true);
        let calls = arm.calls();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        // Resumed by the driver (it reconciles the step), never refused
        // before it as a history with nothing to recover.
        let message = &done.error.as_ref().unwrap().message;
        assert!(
            !message.contains("only settled read-only verifies"),
            "{message}"
        );
        assert_eq!(arm.calls(), calls);
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn a_withdrawn_change_is_refused_before_the_claim() {
        let (w, arm, reader) = setup();
        let intent = w.ops.load(&reader.id).unwrap().intent;
        crate::server::tenant_provisioning::request_cancel(&w.ops, &w.objects, &intent, NOW)
            .unwrap();
        let (calls, before) = (arm.calls(), state(&w, &reader.id));
        let adapted = Adapted::default();
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        refused(&done, Outcome::Blocked, "operation_not_provisionable");
        let done = w.attempt(&full(), &arm, Some(&reader.id));
        refused(&done, Outcome::Blocked, "operation_not_provisionable");
        assert!(adapted.borrow().is_empty());
        assert!(log.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &reader.id)), (calls, before));
    }

    #[test]
    fn a_create_is_not_a_reader_change() {
        let w = world();
        let id = w.submit("a", "contoso");
        let arm = FakeArm::default();
        let adapted = Adapted::default();
        let evidence = Evidence {
            coordination: None,
            scope: None,
            observe: None,
        };
        let done = attempt(&w, (&full(), &evidence), &arm, &id, ATTEMPT, &adapted);
        refused(&done, Outcome::Blocked, "profile_unsupported");
        assert!(w.journal_object(&id).is_none());
        assert_eq!(arm.calls(), 0);
    }

    /// A create whose fresh source reports `timing`, from a clock at `start`.
    fn timed_create(
        start: Option<u64>,
        timing: (u64, u64),
        delay_ms: u64,
        then: fn(),
    ) -> (World, Reader, Attempt) {
        let (w, arm, reader) = setup();
        aca::set_clock_for_test(start);
        let evidence = reader.evidence(timed(&arm, timing, delay_ms, then));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        (w, reader, done)
    }

    /// Nothing published or sealed; the change stays claimed.
    fn unpublished(w: &World, reader: &Reader) {
        assert_eq!(route_reader(w, &reader.tenant), None);
        assert!(w.ops.terminal(&reader.id).unwrap().is_none());
        assert_eq!(
            w.ops.journal(&reader.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
    }

    #[test]
    fn an_observation_aged_past_its_bound_by_later_reads_never_publishes() {
        // 999 ms old against 1000 when observed; the driver's ARM read of
        // the reader app after it takes 2 ms: 1001 > 1000.
        let (w, reader, done) = timed_create(Some(5_000), (999, 1_000), 2, || {});
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);
    }

    #[test]
    fn an_observation_exactly_at_its_bound_after_later_reads_still_publishes() {
        let (w, reader, done) = timed_create(Some(5_000), (999, 1_000), 1, || {});
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn latency_before_the_observation_does_not_age_it() {
        let (w, arm, reader) = setup();
        aca::set_clock_for_test(Some(0));
        // Consumed by a read before the source is called.
        arm.delay_next_read(10_000);
        let evidence = reader.evidence(timed(&arm, (1_000, 1_000), 0, || {}));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
    }

    #[test]
    fn unreadable_backwards_or_overflowing_timing_fails_closed() {
        type Case = (Option<u64>, (u64, u64), u64, fn(), &'static str);
        let cases: [Case; 3] = [
            (
                Some(100),
                (0, 1_000),
                0,
                || aca::set_clock_for_test(None),
                "fleet_clock_unavailable",
            ),
            (
                Some(100),
                (0, 1_000),
                0,
                || aca::set_clock_for_test(Some(50)),
                "fleet_clock_unavailable",
            ),
            (
                Some(100),
                (u64::MAX - 1, u64::MAX),
                2,
                || {},
                "replica_ineligible",
            ),
        ];
        for (start, timing, delay, then, code) in cases {
            let (w, reader, done) = timed_create(start, timing, delay, then);
            refused(&done, Outcome::Failed, code);
            unpublished(&w, &reader);
        }
    }

    #[test]
    fn an_anchor_change_after_the_precheck_never_reserves_against_it() {
        let (w, arm, a) = setup();
        // B: another reader change of the tenant, at the same endpoint,
        // naming another reader app.
        let b = accept(&w, &a.tenant, &named("contoso-reader2"), "info");
        let log = Log::default();
        let (evidence_a, evidence_b) = (
            a.evidence(observer(&arm, &log)),
            b.evidence(observer(&arm, &log)),
        );
        let after_b = RefCell::new(None);
        let adapter =
            |_: Option<&str>, _: &BTreeMap<String, Value>| -> Result<Box<dyn Arm>, ApiError> {
                // A is paused here, after every precheck and before its claim:
                // B runs to completion and publishes its own reader app.
                if after_b.borrow().is_none() {
                    let done = attempt(
                        &w,
                        (&full(), &evidence_b),
                        &arm,
                        &b.id,
                        "worker-b",
                        &Adapted::default(),
                    );
                    assert_eq!(done.outcome, Outcome::Applied);
                    *after_b.borrow_mut() = Some((arm.calls(), w.memory.raw(CONTROL)));
                }
                Ok(Box::new(arm.clone()))
            };
        let done = work_readers(
            &w.objects,
            &w.ops,
            &full(),
            &evidence_a,
            &adapter,
            &a.id,
            ATTEMPT,
            NOW,
        )
        .unwrap();
        refused(&done, Outcome::Failed, "reader_anchor_changed");
        // Nothing planned, reserved, withdrawn or dispatched against B's
        // anchor: B's route and reader app stand as B left them.
        assert_eq!(
            *after_b.borrow(),
            Some((arm.calls(), w.memory.raw(CONTROL)))
        );
        assert_eq!(route_reader(&w, &a.tenant).as_deref(), Some(ENDPOINT));
        assert!(arm.read(&reader_app()).unwrap().is_none());
        let journal = w.ops.journal(&a.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(journal.steps.is_empty());
    }

    thread_local! {
        /// The step [`pause_at`] runs, kept on the test's own thread.
        static PAUSED: RefCell<Option<Box<dyn FnMut() -> bool>>> = const { RefCell::new(None) };
    }

    /// Runs `step` just before each `op` on a store object named like
    /// `needle`, until it returns false: a deterministic pause of the
    /// attempt at that read or write, on the attempt's own thread.
    fn pause_at(memory: &Arc<Memory>, op: Op, needle: &str, step: impl FnMut() -> bool + 'static) {
        PAUSED.set(Some(Box::new(step)));
        rearm(memory.clone(), op, needle.to_owned());
    }

    fn rearm(memory: Arc<Memory>, op: Op, needle: String) {
        let (again, name) = (memory.clone(), needle.clone());
        memory.hook(op, &needle, move || {
            let Some(mut step) = PAUSED.take() else {
                return;
            };
            if step() {
                PAUSED.set(Some(step));
                rearm(again, op, name);
            }
        });
    }

    #[test]
    fn a_sub_millisecond_latency_at_the_bound_is_never_rounded_away() {
        // Observed exactly at its bound; the driver's ARM read after it
        // takes 0.5 ms, inside one millisecond of the clock: it is stale.
        let (w, arm, reader) = setup();
        aca::set_clock_for_test(Some(7));
        aca::advance_clock_by_for_test(Duration::from_micros(400));
        let source = arm.clone();
        let evidence = reader.evidence(Box::new(move |app: &str| {
            let revision = active(&source, app).unwrap();
            source.delay_next_read_by(Duration::from_micros(500));
            Ok(fleet_aged(app, &revision, 1_000, 1_000))
        }));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);
    }

    /// A create observed `age_ms` old against `bound_ms`, whose source
    /// then arms `pause` against the world's store.
    fn publishing(
        (age_ms, bound_ms): (u64, u64),
        pause: impl Fn(&Arc<Memory>, &str) + 'static,
    ) -> (World, Reader, Attempt) {
        let (w, arm, reader) = setup();
        aca::set_clock_for_test(Some(5_000));
        let (source, memory, id) = (arm.clone(), w.memory.clone(), reader.id.clone());
        let evidence = reader.evidence(Box::new(move |app: &str| {
            let revision = active(&source, app).unwrap();
            pause(&memory, &id);
            Ok(fleet_aged(app, &revision, age_ms, bound_ms))
        }));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        (w, reader, done)
    }

    #[test]
    fn a_publication_whose_control_read_is_delayed_past_the_bound_never_publishes() {
        // Every check before the publication passes at the bound; the
        // publication's own control-state read then takes 2 ms.
        let (w, reader, done) = publishing((999, 1_000), |memory, id| {
            let (memory, again) = (memory.clone(), memory.clone());
            // The first read of the change's terminal record after the
            // observation is the publication's own (`publish_readers`).
            pause_at(
                &memory,
                Op::Get,
                &format!("{id}/terminal.json"),
                move || {
                    pause_at(&again, Op::Get, CONTROL, || {
                        aca::advance_clock_for_test(2);
                        false
                    });
                    false
                },
            );
        });
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);
    }

    #[test]
    fn a_publication_retried_after_a_lost_cas_rechecks_the_age() {
        // The publication's first CAS loses to a concurrent control-state
        // write and 2 ms pass: its retry is past the bound.
        let (w, reader, done) = publishing((999, 1_000), |memory, _| {
            let racer = memory.clone();
            pause_at(memory, Op::Put, CONTROL, move || {
                let objects = Objects::new(racer.clone(), CONTROL);
                objects.update(NOW, |current| Ok(current.clone())).unwrap();
                aca::advance_clock_for_test(2);
                false
            });
        });
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);

        // The same race inside the bound still publishes.
        let (w, reader, done) = publishing((998, 1_000), |memory, _| {
            let racer = memory.clone();
            pause_at(memory, Op::Put, CONTROL, move || {
                let objects = Objects::new(racer.clone(), CONTROL);
                objects.update(NOW, |current| Ok(current.clone())).unwrap();
                aca::advance_clock_for_test(2);
                false
            });
        });
        assert_eq!(
            (done.outcome, done.error.map(|e| e.code)),
            (Outcome::Applied, None)
        );
        assert_eq!(route_reader(&w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    /// Arms `step` for the publication's own first CAS attempt: run once
    /// after its next snapshot and bytes are prepared, before its write.
    /// Armed at the first read of the change's terminal record after the
    /// observation (`publish_readers`), so no earlier update consumes it.
    fn while_preparing(step: impl FnMut() + 'static) -> impl Fn(&Arc<Memory>, &str) + 'static {
        let step = std::cell::Cell::new(Some(Box::new(step) as Box<dyn FnMut()>));
        move |memory, id| {
            let mut step = step.take();
            pause_at(memory, Op::Get, &format!("{id}/terminal.json"), move || {
                control_state::on_prepared_for_test(step.take());
                false
            });
        }
    }

    fn published(w: &World, reader: &Reader, done: &Attempt) {
        assert_eq!(
            (done.outcome, done.error.as_ref().map(|e| e.code)),
            (Outcome::Applied, None)
        );
        assert_eq!(route_reader(w, &reader.tenant).as_deref(), Some(ENDPOINT));
    }

    #[test]
    fn a_publication_that_expires_while_preparing_its_write_never_publishes() {
        // Every check, the change callback's included, passes; preparing
        // the next snapshot's bytes then takes it past the bound.
        let (w, reader, done) = publishing(
            (999, 1_000),
            while_preparing(|| aca::advance_clock_for_test(2)),
        );
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);

        // At the bound, even a sub-millisecond preparation is stale.
        let (w, reader, done) = publishing(
            (1_000, 1_000),
            while_preparing(|| aca::advance_clock_by_for_test(Duration::from_micros(1))),
        );
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);
    }

    #[test]
    fn a_publication_prepared_within_or_at_the_bound_publishes() {
        let (w, reader, done) = publishing(
            (999, 1_000),
            while_preparing(|| aca::advance_clock_for_test(1)),
        );
        published(&w, &reader, &done);

        let (w, reader, done) = publishing((1_000, 1_000), while_preparing(|| {}));
        published(&w, &reader, &done);
    }

    /// The publication's first CAS loses to a concurrent control-state
    /// write; preparing its retry's write then takes `ms`.
    fn retried(age_ms: u64, ms: u64) -> (World, Reader, Attempt) {
        publishing((age_ms, 1_000), move |memory, id| {
            let racer = memory.clone();
            while_preparing(move || {
                let racer = racer.clone();
                pause_at(&racer.clone(), Op::Put, CONTROL, move || {
                    let objects = Objects::new(racer.clone(), CONTROL);
                    objects.update(NOW, |current| Ok(current.clone())).unwrap();
                    // Armed after the racer's own update: the retry's.
                    control_state::on_prepared_for_test(Some(Box::new(move || {
                        aca::advance_clock_for_test(ms)
                    })));
                    false
                });
            })(memory, id)
        })
    }

    #[test]
    fn a_retried_publication_rechecks_the_age_after_preparing_each_write() {
        let (w, reader, done) = retried(999, 2);
        refused(&done, Outcome::Failed, "replica_ineligible");
        unpublished(&w, &reader);

        let (w, reader, done) = retried(999, 1);
        published(&w, &reader, &done);
    }

    #[test]
    fn a_same_attempt_plan_settled_after_the_check_is_never_reserved() {
        let (w, arm, a) = setup();
        let c = accept(&w, &a.tenant, &named("contoso-reader2"), "info");
        let log = Log::default();
        let evidence_a = a.evidence(observer(&arm, &log));
        let evidence_c = c.evidence(observer(&arm, &log));
        let intent = w.ops.load(&a.id).unwrap().intent;
        let after = Rc::new(RefCell::new(None));
        let (memory, arm2, id, seen) = (w.memory.clone(), arm.clone(), a.id.clone(), after.clone());
        // A is paused at its plan record, after it computed (and matched)
        // its plan: C publishes another reader app at the same endpoint,
        // then a same-attempt executor of A settles A's plan against it.
        pause_at(
            &w.memory,
            Op::Put,
            &format!("{}/journal.json", a.id),
            move || {
                let ops = Operations::new(memory.clone(), PREFIX);
                let objects = Objects::new(memory.clone(), CONTROL);
                if ops.journal(&id).unwrap().attempt.is_none() {
                    return true; // the claim itself
                }
                let adapter = |_: Option<&str>,
                               _: &BTreeMap<String, Value>|
                 -> Result<Box<dyn Arm>, ApiError> {
                    Ok(Box::new(arm2.clone()))
                };
                let done = work_readers(
                    &objects,
                    &ops,
                    &full(),
                    &evidence_c,
                    &adapter,
                    &c.id,
                    "worker-c",
                    NOW,
                )
                .unwrap();
                assert_eq!(done.outcome, Outcome::Applied);
                let driver = aca::Driver::new(&ops, &arm2, &intent, ATTEMPT, None, POLLS).unwrap();
                driver
                    .reserve_readers(&objects, Some(ENDPOINT), NOW)
                    .unwrap();
                *seen.borrow_mut() = Some((arm2.calls(), memory.raw(CONTROL)));
                false
            },
        );
        let done = attempt(
            &w,
            (&full(), &evidence_a),
            &arm,
            &a.id,
            ATTEMPT,
            &Adapted::default(),
        );
        refused(&done, Outcome::Failed, "reader_anchor_changed");
        // A neither reserved, withdrew, dispatched nor published anything
        // against the plan it never checked; nothing was released.
        assert_eq!(*after.borrow(), Some((arm.calls(), w.memory.raw(CONTROL))));
        assert_eq!(route_reader(&w, &a.tenant).as_deref(), Some(ENDPOINT));
        assert!(arm.read(&reader_app()).unwrap().is_none());
        assert!(w.ops.terminal(&a.id).unwrap().is_none());
        assert_eq!(
            w.ops.journal(&a.id).unwrap().attempt.as_deref(),
            Some(ATTEMPT)
        );
    }

    /// The materialization objects `reader`'s change records, with their
    /// exact bytes: generation binding first, then the operation intent.
    fn materialization(w: &World, reader: &Reader) -> [(String, Vec<u8>); 2] {
        let resolved = reader_inputs::resolve(
            reader_inputs::legacy_for_test(),
            &w.ops.load(&reader.id).unwrap(),
            &[writer("contoso")],
            Some(&archive(&reader.tenant)),
            Some(&reader.approval()),
        )
        .unwrap();
        reader_inputs::Materialization::of(&w.ops, &reader.id, &resolved)
            .objects()
            .map(|(name, bytes)| (name, bytes.to_vec()))
    }

    fn recorded(w: &World, objects: &[(String, Vec<u8>)]) -> Vec<Option<Vec<u8>>> {
        objects.iter().map(|(name, _)| w.memory.raw(name)).collect()
    }

    fn one(attempted: &Attempt) -> (Outcome, Option<&str>) {
        (attempted.outcome, attempted.error.as_ref().map(|e| e.code))
    }

    /// F3.4: attempt A superseded after its claim and before its
    /// materialization record writes neither object; create-only
    /// idempotency is not ownership, so the record is admitted only for
    /// the fence generation A's claim returned.
    #[test]
    fn a_claim_superseded_before_its_materialization_records_nothing() {
        use crate::server::tenant_provisioning::ActuatorStopped;
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let (calls, control) = (arm.calls(), w.memory.raw(CONTROL));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let (memory, id) = (w.memory.clone(), reader.id.clone());
        // At the first journal read after A's claim landed, B takes over
        // with A proven stopped at A's generation.
        pause_at(
            &w.memory,
            Op::Get,
            &format!("{}/journal.json", reader.id),
            move || {
                let ops = Operations::new(memory.clone(), PREFIX);
                let journal = ops.journal(&id).unwrap();
                if journal.attempt.as_deref() != Some(ATTEMPT) {
                    return true;
                }
                let stopped = ActuatorStopped::proven_for_test(ATTEMPT, journal.fence);
                ops.claim(&id, "attempt-b", Some(&stopped)).unwrap();
                false
            },
        );
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(recorded(&w, &objects), vec![None, None]);
        assert_eq!(one(&done), (Outcome::Failed, Some("actuator_fence_stale")));
        assert_eq!((arm.calls(), w.memory.raw(CONTROL)), (calls, control));
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(
            (journal.attempt.as_deref(), journal.fence),
            (Some("attempt-b"), 2)
        );
        assert!(journal.steps.is_empty());
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn an_applied_change_records_its_generation_intent_before_any_effect() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let (calls, control) = (arm.calls(), w.memory.raw(CONTROL));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        // The record precedes every effect: refused, it leaves the change
        // claimed with no reservation, step or ARM call.
        w.memory.fault(Op::Put, &objects[0].0, Fault::Refuse, 0, 1);
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(
            one(&done),
            (Outcome::Failed, Some("operation_store_unavailable"))
        );
        assert_eq!(
            (arm.calls(), w.memory.raw(CONTROL)),
            (calls, control.clone())
        );
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(journal.steps.is_empty());
        assert_eq!(recorded(&w, &objects), vec![None, None]);
        // Retried by its own attempt, it records exactly, then applies.
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        let expected: Vec<_> = objects.iter().map(|(_, b)| Some(b.clone())).collect();
        assert_eq!(recorded(&w, &objects), expected);
        // Names, paths and digests only: no file bytes, no token value.
        let generation: Value = serde_json::from_slice(&objects[0].1).unwrap();
        let intent: Value = serde_json::from_slice(&objects[1].1).unwrap();
        assert_eq!(generation["schema"], "vlite.reader-materialization/1");
        assert_eq!(generation["reader_app_id"], reader.app.as_str());
        assert_eq!(generation["environment_id"], ENV);
        assert_eq!(generation["identity_resource_id"], READER_MI);
        assert_eq!(generation["identity_client_id"], READER_CLIENT);
        assert_eq!(generation["generation"], 1);
        assert_eq!(generation["token_secret_ref"], TOKEN_REF);
        assert!(generation.get("key_secret_ref").is_none());
        assert!(generation.get("reader_create_operation").is_none());
        let approved = reader.approval().delivery;
        let secrets = generation["secrets"].as_array().unwrap();
        assert_eq!(secrets.len(), approved.len());
        for secret in secrets {
            let name = secret["name"].as_str().unwrap();
            assert!(name.ends_with("-g1"), "{name}");
            assert_eq!(secret.as_object().unwrap().len(), 3);
            assert_eq!(
                Some(secret["sha256"].as_str().unwrap()),
                approved.get(name).map(String::as_str)
            );
        }
        let text = String::from_utf8(objects[0].1.clone()).unwrap();
        assert!(!text.contains("public_key") && !text.contains("bytes"));
        assert_eq!(intent["operation_id"], reader.id.as_str());
        assert_eq!(
            intent["reader_profile"],
            sha256_hex(&reader.profile).as_str()
        );
        assert_eq!(intent["scaling_rule"], sha256_hex(&reader.scaling).as_str());
        assert_eq!(
            intent["generation_sha256"],
            sha256_hex(&objects[0].1).as_str()
        );
    }

    #[test]
    fn a_lost_materialization_acknowledgement_is_reconciled_by_exact_readback() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        for (name, _) in &objects {
            w.memory.fault(Op::Put, name, Fault::After, 0, 1);
        }
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        let expected: Vec<_> = objects.iter().map(|(_, b)| Some(b.clone())).collect();
        assert_eq!(recorded(&w, &objects), expected);
    }

    #[test]
    fn an_unconfirmed_materialization_write_is_indeterminate_and_never_guessed() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let (calls, control) = (arm.calls(), w.memory.raw(CONTROL));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let adapted = Adapted::default();
        for (at, (name, _)) in objects.iter().enumerate() {
            // Not applied and not confirmed: unknown, claimed, no effect.
            w.memory.fault(Op::Put, name, Fault::Before, 0, 1);
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            assert_eq!(
                one(&done),
                (Outcome::Unknown, Some("operation_indeterminate")),
                "object {at}"
            );
            assert_eq!(
                (arm.calls(), w.memory.raw(CONTROL)),
                (calls, control.clone())
            );
            assert!(w.memory.raw(name).is_none());
            assert!(w.ops.journal(&reader.id).unwrap().steps.is_empty());
        }
        // No other attempt takes over; its own retry records and applies.
        let other = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            "worker-2",
            &adapted,
        );
        assert_eq!(
            one(&other),
            (Outcome::Blocked, Some("actuator_fence_unproven"))
        );
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        let expected: Vec<_> = objects.iter().map(|(_, b)| Some(b.clone())).collect();
        assert_eq!(recorded(&w, &objects), expected);
    }

    #[test]
    fn a_conflicting_malformed_or_unreadable_record_refuses_before_the_claim() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let edited = |at: usize, edit: fn(&mut Value)| {
            let mut value: Value = serde_json::from_slice(&objects[at].1).unwrap();
            edit(&mut value);
            serde_json::to_vec(&value).unwrap()
        };
        let conflict = "reader_materialization_conflict";
        let invalid = "reader_materialization_invalid";
        let cases: Vec<(usize, Vec<u8>, &str)> = vec![
            (
                0,
                edited(0, |v| v["secrets"][0]["sha256"] = json!("0".repeat(64))),
                conflict,
            ),
            (
                0,
                edited(0, |v| {
                    v["identity_client_id"] = json!("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")
                }),
                conflict,
            ),
            (
                0,
                edited(0, |v| {
                    v["environment_id"] = json!(ENV.replace("vlite-env", "other"))
                }),
                conflict,
            ),
            (
                0,
                edited(0, |v| v["token_secret_ref"] = json!("reader-admin-token2")),
                conflict,
            ),
            (
                0,
                edited(0, |v| {
                    v["reader_app_id"] = json!(reader_app().to_uppercase())
                }),
                conflict,
            ),
            (
                1,
                edited(1, |v| v["reader_profile"] = json!("0".repeat(64))),
                conflict,
            ),
            (
                1,
                edited(1, |v| v["operation_id"] = json!("f".repeat(32))),
                conflict,
            ),
            (0, edited(0, |v| v["extra"] = json!(1)), invalid),
            (
                0,
                edited(0, |v| v["schema"] = json!("vlite.reader-materialization/2")),
                invalid,
            ),
            (1, edited(1, |v| v["secrets"] = json!([])), invalid),
            (0, b"{".to_vec(), invalid),
        ];
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        for (index, (at, bytes, code)) in cases.into_iter().enumerate() {
            for (name, _) in &objects {
                w.memory.remove(name);
            }
            w.memory.set_raw(&objects[at].0, &bytes);
            let (calls, before) = (arm.calls(), state(&w, &reader.id));
            let adapted = Adapted::default();
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            assert_eq!(one(&done), (Outcome::Blocked, Some(code)), "case {index}");
            assert!(adapted.borrow().is_empty(), "case {index}");
            assert_eq!(
                (arm.calls(), state(&w, &reader.id)),
                (calls, before),
                "case {index}"
            );
            assert_eq!(w.memory.raw(&objects[at].0), Some(bytes), "case {index}");
            assert!(w.memory.raw(&objects[1 - at].0).is_none(), "case {index}");
        }
        for (name, _) in &objects {
            w.memory.remove(name);
        }
        // Unreadable: refused, nothing written.
        w.memory.fault(Op::Get, &objects[0].0, Fault::Refuse, 0, 1);
        let before = state(&w, &reader.id);
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(
            one(&done),
            (Outcome::Blocked, Some("operation_store_unavailable"))
        );
        assert_eq!(state(&w, &reader.id), before);
        assert_eq!(recorded(&w, &objects), vec![None, None]);
    }

    #[test]
    fn a_generation_is_never_rebound_and_an_update_shares_its_binding() {
        let (w, arm, first) = created();
        let bound = materialization(&w, &first);
        let log = Log::default();
        // An in-place update of the same files reuses generation 1's exact
        // binding and records its own intent.
        let update = accept(&w, &first.tenant, &reader_app(), "debug");
        let objects = materialization(&w, &update);
        assert_eq!((&objects[0].0, &objects[0].1), (&bound[0].0, &bound[0].1));
        assert_ne!(objects[1].0, bound[1].0);
        let evidence = update.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &update.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(w.memory.raw(&objects[1].0), Some(objects[1].1.clone()));
        // Other files under generation 1: refused before the claim.
        let fresh = || principal_envelope::generate("k1", 1).unwrap().1;
        let rebound = accept_with(&w, &first.tenant, &reader_app(), "info", |s| {
            s.public_keys = fresh()
        });
        let (calls, before) = (arm.calls(), state(&w, &rebound.id));
        let evidence = rebound.evidence(observer(&arm, &log));
        let adapted = Adapted::default();
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &rebound.id,
            ATTEMPT,
            &adapted,
        );
        assert_eq!(
            one(&done),
            (Outcome::Blocked, Some("reader_materialization_conflict"))
        );
        assert!(adapted.borrow().is_empty());
        assert_eq!((arm.calls(), state(&w, &rebound.id)), (calls, before));
        assert_eq!(w.memory.raw(&bound[0].0), Some(bound[0].1.clone()));
        // The same files under a new generation bind it afresh.
        let next = accept_with(&w, &first.tenant, &reader_app(), "info", |s| {
            s.public_keys = fresh();
            s.generation = 2;
        });
        let objects = materialization(&w, &next);
        assert_ne!(objects[0].0, bound[0].0);
        let evidence = next.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &next.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(one(&done), (Outcome::Applied, None));
        assert_eq!(
            recorded(&w, &objects),
            vec![Some(objects[0].1.clone()), Some(objects[1].1.clone())]
        );
        assert_eq!(w.memory.raw(&bound[0].0), Some(bound[0].1.clone()));
    }

    #[test]
    fn a_generation_bound_concurrently_after_the_check_is_never_overwritten() {
        let (w, arm, reader) = setup();
        let objects = materialization(&w, &reader);
        let mut racing: Value = serde_json::from_slice(&objects[0].1).unwrap();
        racing["secrets"][0]["sha256"] = json!("0".repeat(64));
        let racing = serde_json::to_vec(&racing).unwrap();
        let (memory, name, bytes) = (w.memory.clone(), objects[0].0.clone(), racing.clone());
        // Lands after the pre-claim check, just before this record's write.
        w.memory.hook(Op::Put, &objects[0].0, move || {
            memory.set_raw(&name, &bytes)
        });
        let (calls, control) = (arm.calls(), w.memory.raw(CONTROL));
        let log = Log::default();
        let evidence = reader.evidence(observer(&arm, &log));
        let done = attempt(
            &w,
            (&full(), &evidence),
            &arm,
            &reader.id,
            ATTEMPT,
            &Adapted::default(),
        );
        assert_eq!(
            one(&done),
            (Outcome::Failed, Some("reader_materialization_conflict"))
        );
        assert_eq!((arm.calls(), w.memory.raw(CONTROL)), (calls, control));
        assert_eq!(recorded(&w, &objects), vec![Some(racing), None]);
        let journal = w.ops.journal(&reader.id).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(ATTEMPT));
        assert!(journal.steps.is_empty());
        assert!(log.borrow().is_empty());
    }

    #[test]
    fn an_ambiguous_write_whose_readback_fails_stays_indeterminate() {
        for at in 0..2 {
            let (w, arm, reader) = setup();
            let objects = materialization(&w, &reader);
            let (name, bytes) = &objects[at];
            let (calls, control) = (arm.calls(), w.memory.raw(CONTROL));
            let log = Log::default();
            let evidence = reader.evidence(observer(&arm, &log));
            let adapted = Adapted::default();
            // The write lands unacknowledged; its read-back then fails (the
            // pre-claim check's read is skipped). Never a known failure.
            w.memory.fault(Op::Put, name, Fault::After, 0, 1);
            w.memory.fault(Op::Get, name, Fault::Refuse, 1, 1);
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            assert_eq!(
                one(&done),
                (Outcome::Unknown, Some("operation_indeterminate")),
                "object {at}"
            );
            assert_eq!(
                (arm.calls(), w.memory.raw(CONTROL)),
                (calls, control.clone()),
                "object {at}"
            );
            assert!(w.ops.journal(&reader.id).unwrap().steps.is_empty());
            assert_eq!(w.memory.raw(name), Some(bytes.clone()), "object {at}");
            // The store restored, the same attempt reconciles the landed
            // record by its exact bytes and applies.
            let done = attempt(
                &w,
                (&full(), &evidence),
                &arm,
                &reader.id,
                ATTEMPT,
                &adapted,
            );
            assert_eq!(one(&done), (Outcome::Applied, None), "object {at}");
            let expected: Vec<_> = objects.iter().map(|(_, b)| Some(b.clone())).collect();
            assert_eq!(recorded(&w, &objects), expected, "object {at}");
        }
    }
}
