//! DD-009 S2c: the startup of a `--writer-profile disposable-v1` writer,
//! interface section 9 steps 1 to 11, with coordinator decisions 9, 11, 16,
//! 22 and 24, CR-S3-1 and CR-S5-S2a.
//!
//! [`WriterAuthority::prepare_image`] validates the root, takes the single
//! authority observation, plans the exact-base restore from metadata and
//! admits its space, and only then registers a fresh attempt and restores
//! the base into it. [`claim`] then claims once against that same
//! observation and builds the disposable fence, whose data latch stays
//! closed until this attempt's first confirmed baseline (S3). Every failure
//! once the attempt exists quarantines it in place, and nothing is retried:
//! a new process start is a new attempt.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::{Value, json};

use super::super::{
    ApiError, GatewayTrust, Service,
    authority::{AuthorityError, AuthorityStore, HeadRef, Observed, Phase, WriterProfile},
    backup_policy::Policy,
    cloud_backup::{
        Cond, ObjectStore, Sets, StoreError, Target,
        archive::RestorePlan,
        create_private_subdir, hash_file, sha_hex,
        work::{AttemptWork, RestorePermit},
    },
    cloud_recovery::{rename_no_replace, sync_directory},
    image_quarantine::{CapacitySample, Context, Evidence, Peak, Reservation, Unknown},
    secret_projection::SecretProjection,
    tenant_provisioning::{
        guard::{self, Guards},
        projection::Witness,
    },
    writer_fence::{
        State, WriterFence, admission,
        attempt::{AttemptIdentity, AttemptNonce, ClaimLinkage},
    },
};
use super::{
    WriterAuthority,
    barrier::{self, Barrier, Site},
    base_refusal, check_profile, describe,
    image::{
        self, Attempt, AttemptRecord, BaseRef, Restored,
        capacity::{CapacityFile, Volume},
        history,
        journal::WorkJournal,
        membership::{CLAIM_CAPACITY_SCHEMA, ClaimCapacity, Expected, MemberDraft, Membership},
    },
    mismatch, restore_error, restore_permitted,
};

#[cfg(test)]
pub(super) mod tests;
mod work;

use work::DisposableWork;

/// CR-S3-1: [`admission::bind`]'s refusals of an enrolled attempt without an
/// archive policy, or without its budget, made before anything is created so
/// a configuration error never registers an attempt.
const NEEDS_POLICY: &str = "invalid_arguments: archive_policy_invalid: a DD-009 disposable writer needs an archive policy file";
const NEEDS_BUDGET: &str = "invalid_arguments: archive_policy_invalid: a DD-009 disposable writer needs disposable_writer.max_unarchived_commits and max_unarchived_bytes";
/// Decision 24(d), slice C: the binary requires `--writer-image-capacity-file`
/// for disposable-v1; a start configured without one is refused at the
/// precheck all the same.
const NEEDS_CAPACITY: &str = "invalid_arguments: a DD-009 disposable writer needs --writer-image-capacity-file (its measured capacity profile)";

/// Decision 27: DD-009 v1 tenants are not memory tenants. A bindings file is
/// installed only after the claim and the bind, so the claim could not bind
/// its generation (decision 26 I-4); it is refused at the precheck.
fn memory_bindings_unsupported() -> String {
    base_refusal(
        "writer_memory_bindings_unsupported",
        "a DD-009 disposable writer serves no memory bindings; remove --memory-bindings-file and VLITE_MEMORY_BINDINGS_FILE",
    )
}

fn now() -> u64 {
    super::super::admin::now_ms() as u64
}

/// Decision 24(e), slice C: reserves the restore's measured `peak` for the
/// attempt `owner` (work `restore`) on the volume's ledger, by S6's sample
/// CAS ([`work::reserve`]). Each admission holds at equality; no room, or a
/// volume that cannot be measured, is 507 before anything is registered.
fn reserve_restore(
    volume: &Volume,
    context: &Context,
    owner: &AttemptNonce,
    peak: Peak,
) -> Result<Reservation, String> {
    work::reserve(volume, context, &owner.hex(), "restore", peak)
        .map_err(|error| image::capacity_refusal("reserve the restore's peak", &error, true))
}

/// Decision 38 (producer 1): registers the `planned` attempt as a member of
/// its epoch's membership ledger in the authority `store`, with the
/// observation its claim will condition on. A sealed epoch is 409
/// `writer_image_membership_sealed`; a registration the ledger cannot settle
/// is 503 `writer_authority_unavailable`.
fn register_member(
    store: &AuthorityStore,
    planned: &AttemptRecord,
    context: &Context,
    volume: &str,
    provenance: &history::Provenance,
) -> Result<(), String> {
    let objects = store.objects();
    Membership::open(objects.as_ref(), store.prefix(), planned.epoch)?.register(MemberDraft {
        nonce: planned.nonce.clone(),
        context: context.clone(),
        volume: volume.to_owned(),
        provenance: provenance.clone(),
        expected: Expected {
            revision: planned.revision.clone(),
            etag: planned.etag.clone(),
            base: planned.base.clone(),
        },
        registered_unix_ms: now(),
    })?;
    Ok(())
}

/// Decision 41 (P2a): the restored attempt's capacity record, built once,
/// immediately before its publication: the capacity file its volume was
/// opened with, exactly, and one sample of that volume under its ledger's
/// shared lock, after the restore's release. A volume that cannot be
/// measured fails closed, 507.
fn capacity_record(image: &PreparedImage) -> Result<ClaimCapacity, String> {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let parts = image
        .work
        .as_ref()
        .ok_or_else(|| "internal_error: the attempt's work port was already built".to_owned())?;
    let sample = parts.volume.sample().map_err(|error| {
        image::capacity_refusal("sample the image volume before the claim", &error, true)
    })?;
    let file = parts.volume.file();
    Ok(ClaimCapacity {
        schema: CLAIM_CAPACITY_SCHEMA.into(),
        epoch: image.observed.record.epoch,
        nonce: image.nonce.hex(),
        volume: parts.volume.id().to_owned(),
        capacity_file_sha256: file.file_sha256.clone(),
        capacity_file: BASE64_STANDARD.encode(file.bytes()),
        sample,
        sampled_unix_ms: now(),
    })
}

/// S3's review of C1'' (items 3 and 4): the restored attempt's one release of
/// its whole restore reservation. A release is a relative decrement whose
/// readback can fail after its durable write, so it is never retried: a
/// retry could release twice, or find the record gone.
fn release_restore(volume: &Volume, reservation: &Reservation) -> Evidence<()> {
    let released = volume.release(
        &reservation.id,
        reservation.peak.additional_bytes,
        reservation.peak.inodes,
    );
    #[cfg(test)]
    if released.is_ok() && tests::lose_release_answer() {
        return Err(Unknown::Persistence);
    }
    released
}

/// Pool review `852b99d6` F1 (coordinator ruling): a start whose history
/// registration (C2c) or allocation fails synchronously, after its
/// reservation and before any restore work could start (no download
/// directory, no permit), releases that exact reservation, once, and refuses
/// with the registration's or allocation's own `error`. A release whose
/// answer is lost is never retried; the refusal says so, and the ledger holds
/// what that one release left. A crash, or a reserve whose answer was lost,
/// keeps the charge (decision 24(j)).
fn release_unused(volume: &Volume, reservation: &Reservation, error: String) -> String {
    match release_restore(volume, reservation) {
        Ok(()) => error,
        Err(released) => format!(
            "{error}; the restore's reservation was released once, without a confirmed answer ({released:?}): the ledger holds what that release left"
        ),
    }
}

/// Slice C2d: a restored attempt whose work journal (C2b) cannot be created
/// at `<attempt>/work/`. A full volume is 507; a `work/` the fresh attempt
/// already holds is `writer_image_attempt_exists`, never opened or used; a
/// write whose durability is unproven is 503.
fn journal_refusal(error: &Unknown) -> String {
    match error {
        Unknown::Capacity => {
            let error =
                image::space_error("the volume has no space for the attempt's work journal");
            format!("{}: {}", error.code, error.message)
        }
        Unknown::Changed => image::attempt_exists("work journal"),
        error => {
            let error = super::super::cloud_backup::work::unavailable(format!(
                "the attempt's work journal could not be created durably ({error:?})"
            ));
            format!("{}: {}", error.code, error.message)
        }
    }
}

/// Slice C2d: what a restored attempt's claim builds its work port from: the
/// capacity context it reserved under, its image volume, and its own work
/// journal, created after the restore's release and never reopened.
struct WorkParts {
    context: Context,
    volume: Volume,
    journal: WorkJournal,
}

/// A disposable writer's restored attempt, between its restore and its one
/// claim. Dropped unclaimed, because the startup stopped first, it is
/// quarantined.
pub(super) struct PreparedImage {
    attempt: Attempt,
    observed: Observed,
    nonce: AttemptNonce,
    site: Site,
    lineage: u64,
    sequence: u64,
    keyed_policy: Option<Policy>,
    pending: Option<PendingWriter>,
    /// Slice C2c: the attempt's published registration, which its claim
    /// request extends.
    history: history::History,
    /// Taken once, by the claim.
    work: Option<WorkParts>,
    claimed: bool,
}

impl Drop for PreparedImage {
    fn drop(&mut self) {
        if !self.claimed {
            self.attempt.quarantine(
                "internal_error: the writer startup stopped before its claim".into(),
                now(),
            );
        }
    }
}

struct PendingWriter {
    trust: GatewayTrust,
    projection: SecretProjection,
    mount: Value,
}

impl PendingWriter {
    fn check(
        &self,
        store: &AuthorityStore,
        observed: &Observed,
        target: &Target,
    ) -> Result<Witness, String> {
        let record = &observed.record;
        let refused = || {
            mismatch(
                "the encrypted writer needs its original pending Create and write-enabled guard",
            )
        };
        let (guard, version) = Guards::of(store)
            .version()
            .map_err(restore_error)?
            .ok_or_else(refused)?;
        // This launch is for the first transfer only, never a later manual failover.
        if version.trim().is_empty()
            || observed.etag.trim().is_empty()
            || record.epoch != 2
            || record.base.as_ref().is_none_or(|base| base.epoch != 1)
            || guard.state != guard::State::WriteEnabled
            || guard.tenant != record.scope_id
            || !self
                .projection
                .matches_writer(&guard.operation_id, target)?
            || self.projection.report().map_err(restore_error)? != self.mount
            || Sets::read_owner(&*store.objects(), store.prefix())
                .map_err(restore_error)?
                .is_none_or(|(owner, etag)| {
                    owner != record.installation_id || etag.trim().is_empty()
                })
        {
            return Err(refused());
        }
        let lineage = u64::from_str_radix(&record.lineage, 16).map_err(|_| refused())?;
        self.trust
            .pending_writer(&guard.tenant, lineage, &guard.operation_id)
            .map_err(restore_error)?
            .ok_or_else(refused)
    }
}

impl WriterAuthority {
    /// Section 9 for `--writer-profile disposable-v1`, before the database
    /// is opened, in decision 24's order with slice C's capacity steps:
    /// refuses a missing policy or budget (CR-S3-1), a memory-bindings file
    /// (decision 27) and a missing or invalid capacity file (decision 24(d));
    /// validates `root` (creating it if absent); refuses a capacity file that
    /// is not this binary's measured profile on the root's filesystem; opens
    /// the volume's capacity ledger (C1); reads the authority once and
    /// refuses a record this writer cannot claim; observes this process's
    /// identity, replica and binary (C2c); plans the exact-base
    /// restore from metadata and refuses a plan outside the capacity file's
    /// measured restore envelope. Only then does it draw the attempt's nonce,
    /// register its restore with the injection seam and announce it (test
    /// and fault-barrier builds; review G6), register it as a member of its
    /// epoch's membership ledger in the authority store (decision 38),
    /// reserve the restore's measured peak on the ledger, publish the
    /// attempt's registration in its epoch's
    /// history (C2c), allocate the fresh attempt (intent, then
    /// directory; an existing one is `writer_image_attempt_exists`) and
    /// restore the exact base into it through C's restore permit. A
    /// registration or allocation that fails releases the reservation once
    /// (review F1). A restored attempt releases its whole reservation before
    /// it serves; a failed restore keeps it. Returns the restore report. One
    /// shot: a second call, or one after [`Self::prepare_database`], is
    /// refused.
    #[doc(hidden)]
    pub fn prepare_image(&mut self, root: &Path) -> Result<Value, String> {
        self.prepare_image_with(root, None)
    }

    #[doc(hidden)]
    pub fn prepare_pending_image(
        &mut self,
        root: &Path,
        trust: GatewayTrust,
        projection: SecretProjection,
    ) -> Result<Value, String> {
        let mount = projection.report().map_err(restore_error)?;
        self.prepare_image_with(
            root,
            Some(PendingWriter {
                trust,
                projection,
                mount,
            }),
        )
    }

    fn prepare_image_with(
        &mut self,
        root: &Path,
        pending: Option<PendingWriter>,
    ) -> Result<Value, String> {
        if self.prepared.is_some() || self.image.is_some() {
            return Err(base_refusal(
                "writer_authority_conflict",
                "writer startup was already prepared; it cannot be retried",
            ));
        }
        match &self.policy {
            None => return Err(NEEDS_POLICY.into()),
            Some(policy) if policy.disposable_writer.is_none() => return Err(NEEDS_BUDGET.into()),
            Some(_) => {}
        }
        if self.memory_bindings {
            return Err(memory_bindings_unsupported());
        }
        if self.binding.is_some() {
            return Err(base_refusal(
                "writer_authority_binding_mismatch",
                "a disposable writer does not support --authority-binding",
            ));
        }
        if self.encryption_key.is_some() != pending.is_some() {
            return Err(base_refusal(
                "writer_authority_base_unverified",
                "an encrypted disposable writer requires managed pending startup with --archive-before-ack",
            ));
        }
        // Decision 24(d), slice C: the measured capacity profile, loaded at
        // the precheck (strict and bounded), before anything is created.
        let capacity = match &self.capacity_file {
            None => return Err(NEEDS_CAPACITY.into()),
            Some(path) => CapacityFile::load(path)?,
        };
        let root = image::validate_root(root)?;
        // Slice C's approved order: this binary's measured profile on this
        // root's filesystem, then the volume's capacity ledger (C1), both
        // before the authority is read.
        capacity.check_platform(&root).map_err(|_| {
            image::capacity_invalid(
                "the capacity file is not this binary's measured profile on this root: its OS, architecture, filesystem or binary SHA-256 differs, or one cannot be observed",
            )
        })?;
        let volume = Volume::open(&root, &capacity).map_err(|error| {
            image::capacity_refusal("open the image volume's capacity ledger", &error, false)
        })?;
        let observed = self.store.read().map_err(|error| match error {
            AuthorityError::Invalid => mismatch("the archived base authority record is invalid"),
            error => describe(error),
        })?;
        if let Some(writer) = &pending {
            writer.check(&self.store, &observed, &self.target)?;
        }
        let (mut image, report) = self.restore_attempt(root, volume, observed)?;
        image.pending = pending;
        self.image = Some(image);
        Ok(report)
    }

    // Select the base from the same observation the eventual claim must use.
    // A crashed writer still owns its epoch; do not even register a new attempt.
    fn restore_attempt(
        &self,
        root: image::Root,
        volume: Volume,
        observed: Observed,
    ) -> Result<(PreparedImage, Value), String> {
        let record = &observed.record;
        check_profile(record, Some(WriterProfile::DisposableV1))?;
        if record.writer_id.is_some() {
            return Err(
                "writer_authority_claimed: explicit failover is required before another writer starts"
                    .into(),
            );
        }
        let Some(base) = record.base.clone() else {
            return Err(image::base_missing());
        };
        if record.phase != Phase::Recovering || base.epoch >= record.epoch {
            return Err(mismatch("the base must precede the recovering epoch"));
        }
        let capacity = volume.file();
        // Slice C2c: this process's identity, replica and binary, observed
        // once, after the authority's checks and before the attempt's first
        // effect (its nonce, announcement and reservation).
        let provenance = history::Provenance::observe()?;
        // Decision 24: capacity admission precedes the attempt, from the
        // exact base's metadata (no pin, no payload) and the same
        // observation. Slice C: the plan must lie inside the capacity file's
        // measured restore envelope, whose constant peak is reserved below.
        let plan = self
            .sets
            .restore_plan_with_key(&base, self.encryption_key.as_ref())
            .map_err(restore_error)?;
        let peak = capacity.restore_peak(&plan).map_err(|_| {
            let error = image::space_error(format!(
                "the restore plan of base {} (database {} bytes, bundle {} bytes, archived segments {} bytes) exceeds the capacity file's measured restore envelope",
                base.set_id, plan.database, plan.bundle, plan.segments
            ));
            format!("{}: {}", error.code, error.message)
        })?;
        // Reject an impossible keyed start before registration. The later
        // restore reservation and post-restore claim still sample again.
        if self.encryption_key.is_some() {
            let growth = self
                .policy
                .as_ref()
                .and_then(|policy| policy.disposable_writer)
                .ok_or(NEEDS_BUDGET)?
                .max_unarchived_bytes;
            ClaimedAttempt::admit_keyed_restore(&volume, plan, &peak, growth)?;
            if capacity.measurement_profile_id == image::capacity::PENDING_PROFILE {
                capacity
                    .check_pending_storage(root.path())
                    .map_err(|error| {
                        image::capacity_refusal("allocate the Pending writer budget", &error, true)
                    })?;
            }
        }
        // Review G6: the nonce and the attempt's paths, with no filesystem
        // effect. The restore's injection registration (its staging path
        // only) and the S7 announcement come before the allocation, so a
        // harness at the continue gate can arm the restore or occupy the
        // attempt; a registration ends with the restore or the start.
        let nonce = image::new_nonce()?;
        let planned = AttemptRecord {
            installation_id: record.installation_id.clone(),
            scope_id: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            target: self.target.clone(),
            epoch: record.epoch,
            nonce: nonce.hex(),
            revision: record.revision.clone(),
            etag: observed.etag.clone(),
            base: BaseRef {
                set_id: base.set_id.clone(),
                epoch: base.epoch,
                sequence: base.sequence,
                manifest_sha256: base.manifest_sha256.clone(),
            },
        };
        let site = Site {
            tenant: record.scope_id.clone(),
            attempt: nonce.hex(),
            epoch: record.epoch,
            request: None,
        };
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        let injectable =
            Injectable::open(&site.attempt, &image::planned_download(&root, &planned))?;
        announce(&site, &self.store)?;
        // Decision 24(e), slice C's approved order: after the announcement
        // and before the attempt exists, the restore's measured peak is
        // reserved on the volume's ledger. A refusal registers nothing; an
        // allocation that then fails releases it once (review F1).
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: record.installation_id.clone(),
            scope: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            store_prefix: self.target.prefix.clone(),
            measurement: Some(capacity.measurement()),
        };
        // Decision 38 (producer 1): the attempt joins epoch E's membership
        // ledger in the authority store, after its nonce and before its
        // first effect on the volume, its reservation. A sealed epoch is
        // 409 `writer_image_membership_sealed`, and a registration that
        // cannot be settled is 503; either refuses with nothing reserved,
        // registered or allocated.
        register_member(&self.store, &planned, &context, volume.id(), &provenance)?;
        let reservation = reserve_restore(&volume, &context, &nonce, peak)?;
        // Slice C2c: the attempt's registration, published in its epoch's
        // history before its intent. Review F1: a registration or an
        // allocation that fails synchronously, before any restore work,
        // releases the reservation once.
        let history = match history::History::register(
            &root,
            history::Registration::new(
                planned.clone(),
                context.clone(),
                volume.id(),
                &reservation,
                &provenance,
                now(),
            ),
        ) {
            Ok(history) => history,
            Err(error) => return Err(release_unused(&volume, &reservation, error)),
        };
        let mut attempt = match Attempt::allocate(&root, planned, now()) {
            Ok(attempt) => attempt,
            Err(error) => return Err(release_unused(&volume, &reservation, error)),
        };
        let restored = self.restore_image(
            &mut attempt,
            &observed,
            &base,
            &site,
            (nonce, plan, reservation.clone()),
        );
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        drop(injectable);
        match restored {
            Ok((lineage, report)) => {
                // S3's review of C1'' (items 3 and 4): the restored bytes
                // count in U now, so the whole restore reservation is
                // released, once, before the attempt serves. A failed release
                // is never retried: the attempt is quarantined, and whatever
                // the ledger holds stays.
                if let Err(error) = release_restore(&volume, &reservation) {
                    return Err(attempt.quarantine(
                        image::capacity_refusal(
                            "release the restore's capacity reservation",
                            &error,
                            false,
                        ),
                        now(),
                    ));
                }
                // Slice C2d: the attempt's own work journal (C2b), created
                // once at `<attempt>/work/`, after the release and before the
                // claim, which builds the attempt's work port on it.
                let journal = match WorkJournal::create(&attempt.work()) {
                    Ok(journal) => journal,
                    Err(error) => return Err(attempt.quarantine(journal_refusal(&error), now())),
                };
                let image = PreparedImage {
                    attempt,
                    observed,
                    nonce,
                    site,
                    lineage,
                    sequence: base.sequence,
                    keyed_policy: self.encryption_key.as_ref().and(self.policy.clone()),
                    pending: None,
                    history,
                    work: Some(WorkParts {
                        context,
                        volume,
                        journal,
                    }),
                    claimed: false,
                };
                Ok((image, report))
            }
            // The restore's charge stays: its bytes may be on the volume.
            Err(error) => Err(attempt.quarantine(error, now())),
        }
    }

    /// Section 9 step 6 inside the allocated attempt, after its S7
    /// announcement: the verified restore installed as the attempt's
    /// database. Its `download/` is checked for the plan's need (section 8,
    /// retained after the reservation), then the base is restored through
    /// C's restore permit (CR-S3-7). Each archived checkpoint it replays
    /// reaches `during-restore-replay` at the attempt's site (decision 22(d),
    /// S2d ruling). A full volume on the way is
    /// `writer_image_space_insufficient` (decisions 16a and 22). Returns the
    /// restored lineage and the report.
    fn restore_image(
        &self,
        attempt: &mut Attempt,
        observed: &Observed,
        base: &HeadRef,
        site: &Site,
        (nonce, plan, reservation): (AttemptNonce, RestorePlan, Reservation),
    ) -> Result<(u64, Value), String> {
        let download = attempt.download();
        create_private_subdir(&download)
            .map_err(|error| image::io_refusal("create the restore staging directory", error))?;
        // The S6 wiring plan's section 4.1 step 5: the free space measured
        // where the restore lands still covers the plan's need, and fails
        // closed, before any pin or payload.
        image::check_space(&download, plan.needed())?;
        let permit = RestorePermit::new(
            nonce,
            observed.record.epoch,
            base.clone(),
            plan,
            reservation,
            download.clone(),
        )
        .map_err(|error| match error {
            Unknown::Capacity => {
                image::capacity_refusal("permit the restore of its plan", &Unknown::Capacity, true)
            }
            error => format!("internal_error: the restore permit was refused: {error:?}"),
        })?;
        let restored = {
            #[cfg(any(test, feature = "ha-fault-barriers"))]
            let _replay = super::super::writer_fence::barrier_site::enter(Some(site.clone()));
            let watch = image::LocalFull::watch();
            restore_permitted(
                &self.sets,
                &observed.record,
                base,
                permit,
                "writer image restore",
                self.encryption_key.as_ref(),
            )
            .map_err(|error| image::full_volume(&watch, error))
        };
        let (staged, lineage) = restored?;
        let installed = attempt.database();
        rename_no_replace(&staged, &installed)
            .map_err(|error| image::io_refusal("install the restored database", error))?;
        sync_directory(attempt.dir())
            .map_err(|error| image::io_refusal("make the restored database durable", error))?;
        let (sha, bytes) = hash_file(&installed)
            .map_err(|error| image::io_refusal("hash the restored database", error))?;
        attempt.restored(Restored {
            commits: base.sequence,
            bytes,
            database_sha256: sha,
        })?;
        Ok((
            lineage,
            json!({
                "set_id": base.set_id, "epoch": base.epoch, "sequence": base.sequence,
                "lineage": observed.record.lineage, "attempt": site.attempt, "bytes": bytes,
            }),
        ))
    }

    /// The restored attempt's database and its private backup state
    /// directory, once [`Self::prepare_image`] succeeded.
    #[doc(hidden)]
    pub fn image_paths(&self) -> Option<(PathBuf, PathBuf)> {
        self.image
            .as_ref()
            .map(|image| (image.attempt.database(), image.attempt.backup_state()))
    }
}

/// S7 hook item 3, test and fault-barrier builds only: announce this
/// attempt to the control channel and attach the writer's own authority
/// store, before the attempt is allocated (review G6), the restore and every
/// startup barrier.
#[cfg(any(test, feature = "ha-fault-barriers"))]
fn announce(site: &Site, store: &AuthorityStore) -> Result<(), String> {
    let failed = |error: barrier::control::Error| format!("ha_control_failed: {error}");
    barrier::control::announce_attempt(site).map_err(failed)?;
    if let Some(control) = barrier::control::active() {
        let store = AuthorityStore::new(store.objects(), store.prefix().to_owned());
        control
            .attach_authority(site, std::sync::Arc::new(store))
            .map_err(failed)?;
    }
    Ok(())
}

#[cfg(not(any(test, feature = "ha-fault-barriers")))]
fn announce(_site: &Site, _store: &AuthorityStore) -> Result<(), String> {
    Ok(())
}

/// S2d `inject-storage-full` (decision 22(b)), test and fault-barrier
/// builds only: an attempt's restore accepts injections under its staging
/// path from before its announcement, whose continue gate is where the
/// harness arms one, and so before the attempt is allocated (review G6),
/// until this guard drops as the restore ends or the start stops first. An
/// unspent injection ends with it, and a later one is late.
#[cfg(any(test, feature = "ha-fault-barriers"))]
struct Injectable<'a>(&'a str);

#[cfg(any(test, feature = "ha-fault-barriers"))]
impl<'a> Injectable<'a> {
    fn open(attempt: &'a str, download: &Path) -> Result<Self, String> {
        super::super::cloud_backup::inject::register(attempt, download)
            .map_err(|error| format!("internal_error: {error}"))?;
        Ok(Self(attempt))
    }
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
impl Drop for Injectable<'_> {
    fn drop(&mut self) {
        super::super::cloud_backup::inject::close(self.0);
    }
}

/// Keep the same stores the keyed restore authenticated. Reconnecting from a
/// second policy read could select a different identity after the claim.
pub(in crate::server) struct ClaimedAttempt {
    pub(in crate::server) work: Arc<dyn AttemptWork>,
    volume: Volume,
    database: PathBuf,
    backup_state: PathBuf,
    policy: Policy,
    sets: super::Sets,
}

const PUBLICATION_CALLS: u64 = 5;
const CLAIM_AND_RUNTIME_BYTES: u64 = history::MAX_RECORD_BYTES
    + 2 * image::MAX_WITNESS_BYTES
    + 4 * super::super::backup_policy::MAX_FILE;
const REFERENCE_BLOCK: u64 = 4096;
// Lineage, epoch, history, history-staging, intents, attempt, download
// and work directories; registration, intent, image and empty journal.
// The restored database is charged separately except for its block tail.
const BEFORE_CLAIM: Peak = Peak {
    additional_bytes: history::MAX_RECORD_BYTES
        + 2 * image::MAX_WITNESS_BYTES
        + 9 * REFERENCE_BLOCK,
    inodes: 8 + 4,
};
// Claim request, receipt, replacement image, backup and staging directories,
// installation ID and state. Allow a partial spool block and the first
// baseline's journal lines (no rotation on a successful fresh publication).
const BEFORE_WRITE: Peak = Peak {
    additional_bytes: CLAIM_AND_RUNTIME_BYTES
        + PUBLICATION_CALLS * image::journal::MAX_LINE_BYTES
        + 3 * REFERENCE_BLOCK,
    inodes: 7,
};

/// A checkpoint can fall back to a full snapshot before upload registration.
/// Budget a rotation at each journal call, including a previously failed append.
/// The volume sample already counts prior spools, journals and abandoned files.
fn publication_peak(database: u64, growth: u64) -> Evidence<Peak> {
    use image::journal::{MAX_LINE_BYTES, SUMMARY_MAX_BYTES};
    const METADATA: u64 = PUBLICATION_CALLS * (MAX_LINE_BYTES + SUMMARY_MAX_BYTES)
        + 2 * image::capacity::MAX_LEDGER_BYTES
        + 4 * super::super::backup_policy::MAX_FILE;
    // Allow for the metered frames in both the database and the new copy.
    let spool = database.checked_add(growth).ok_or(Unknown::Capacity)?;
    if spool > super::super::cloud_backup::MAX_DATABASE_BYTES {
        return Err(Unknown::Capacity);
    }
    let additional_bytes = spool
        .checked_add(growth)
        .and_then(|n| n.checked_add(METADATA))
        .ok_or(Unknown::Capacity)?;
    Ok(Peak {
        additional_bytes,
        // Summary/segment pairs, spool, ledger replacements and status files.
        inodes: 2 * PUBLICATION_CALLS + 1 + 2 + 4,
    })
}

impl ClaimedAttempt {
    /// The post-restore sample precedes the local claim request, receipt,
    /// image replacement, backup and staging directories, installation ID
    /// and initial policy/status. Leave room for these before the first cut.
    fn first_publication_peak(database: u64) -> Evidence<Peak> {
        let snapshot = publication_peak(database, 0)?;
        Ok(Peak {
            additional_bytes: snapshot
                .additional_bytes
                .checked_add(CLAIM_AND_RUNTIME_BYTES)
                .ok_or(Unknown::Capacity)?,
            inodes: snapshot.inodes + BEFORE_WRITE.inodes,
        })
    }

    /// Both peaks are relative to the post-restore sample. Only the first
    /// write needs to retain the baseline while staging its replacement.
    pub(in crate::server) fn startup_peaks(database: u64, growth: u64) -> Evidence<[Peak; 2]> {
        let baseline = Self::first_publication_peak(database)?;
        let mut write = publication_peak(database, growth)?;
        write.additional_bytes = write
            .additional_bytes
            .checked_add(database)
            .ok_or(Unknown::Capacity)?;
        write.inodes += 1;
        Ok([baseline, write])
    }

    /// The claim sample cannot include files created by the claim and
    /// baseline. The baseline floor already includes claim records, but
    /// the first-write floor includes only the retained spool, not setup.
    pub(in crate::server) fn claim_peak(database: u64, growth: u64) -> Evidence<Peak> {
        let [baseline, write] = Self::startup_peaks(database, growth)?;
        let baseline_bytes = baseline
            .additional_bytes
            .checked_add(2 * REFERENCE_BLOCK)
            .ok_or(Unknown::Capacity)?;
        let write_bytes = write
            .additional_bytes
            .checked_add(BEFORE_WRITE.additional_bytes)
            .ok_or(Unknown::Capacity)?;
        Ok(Peak {
            additional_bytes: baseline_bytes.max(write_bytes),
            inodes: baseline.inodes.max(write.inodes + BEFORE_WRITE.inodes),
        })
    }

    pub(in crate::server) fn admit_startup(
        sample: &CapacitySample,
        database: u64,
        growth: u64,
    ) -> Evidence<()> {
        // The materialized database is already in measured use. A smaller
        // physical allocation must not undercut the logical sizing floor.
        let mut required = sample.clone();
        required.used = required.used.max(database);
        image::capacity::admit(&required, &Self::claim_peak(database, growth)?)
    }

    /// The ledger is already open, but neither the attempt layout nor
    /// the restored database is in the pre-download volume sample.
    pub(in crate::server) fn planned_peak(database: u64, growth: u64) -> Evidence<Peak> {
        let claim = Self::claim_peak(database, growth)?;
        Ok(Peak {
            additional_bytes: claim
                .additional_bytes
                .checked_add(database)
                .and_then(|n| n.checked_add(BEFORE_CLAIM.additional_bytes))
                .ok_or(Unknown::Capacity)?,
            inodes: claim.inodes + BEFORE_CLAIM.inodes + 1,
        })
    }

    pub(super) fn admit_planned(
        sample: &CapacitySample,
        database: u64,
        growth: u64,
    ) -> Evidence<()> {
        image::capacity::admit(sample, &Self::planned_peak(database, growth)?)
    }

    // A hypothetical fresh replacement has no sample: include the root,
    // capacity directory and installed ledger. Only one image.json remains
    // after replacement; its temporary copy uses publication headroom.
    pub(in crate::server) const RESTART_METADATA_BYTES: u64 = image::capacity::MAX_VOLUME_BYTES
        + image::capacity::MAX_LEDGER_BYTES
        + 2 * REFERENCE_BLOCK
        + BEFORE_CLAIM.additional_bytes
        + BEFORE_WRITE.additional_bytes
        - image::MAX_WITNESS_BYTES;

    // A new epoch must be able to publish the restored database as its own
    // baseline. Its configuration bundle can be larger than the seed's.
    fn baseline_restore(database: u64) -> RestorePlan {
        RestorePlan {
            database,
            bundle: super::super::recovery_bundle::MAX_BYTES,
            segments: 0,
        }
    }

    fn restart_budget(
        database: u64,
        growth: u64,
        restore_peak: u64,
        overhead: u64,
    ) -> Evidence<u64> {
        let [baseline, write] = Self::startup_peaks(database, growth)?;
        database
            .checked_add(baseline.additional_bytes.max(write.additional_bytes))
            .and_then(|bytes| {
                bytes
                    .max(restore_peak)
                    .checked_add(Self::RESTART_METADATA_BYTES)
            })
            .and_then(|bytes| bytes.checked_add(overhead))
            .ok_or(Unknown::Capacity)
    }

    /// Before a record is chosen, use the smallest permitted ceiling and
    /// ledger overhead. The actual record and free reserve can require more.
    pub(in crate::server) fn minimum_replacement_budget(
        seed: &RestorePlan,
        growth: u64,
    ) -> Evidence<u64> {
        let ceiling = seed
            .database
            .checked_add(seed.segments)
            .and_then(|bytes| bytes.checked_add(growth))
            .ok_or(Unknown::Capacity)?;
        Self::restart_budget(
            ceiling,
            growth,
            seed.needed().max(Self::baseline_restore(ceiling).needed()),
            image::capacity::generator::MIN_OVERHEAD_BYTES,
        )
    }

    pub(super) fn baseline_fit(file: &CapacityFile, database: u64, growth: u64) -> Evidence<u64> {
        let restore = file.restore_peak(&Self::baseline_restore(database))?;
        let required = Self::restart_budget(
            database,
            growth,
            restore.additional_bytes,
            file.overhead_bytes,
        )?;
        if required > file.budget_bytes {
            return Err(Unknown::Capacity);
        }
        Ok(required)
    }

    /// Both a real attempt and an offline exercise check the encoded tail
    /// before download. The logical restart floor is not a space reservation.
    pub(super) fn admit_keyed_restore(
        volume: &Volume,
        plan: RestorePlan,
        peak: &Peak,
        growth: u64,
    ) -> Result<u64, String> {
        let refuse = |error| {
            image::capacity_refusal(
                "hold the encrypted restore's first publication and first write",
                &error,
                true,
            )
        };
        let database = plan
            .database
            .checked_add(plan.segments)
            .ok_or_else(|| refuse(Unknown::Capacity))?;
        let required = Self::baseline_fit(volume.file(), database, growth).map_err(refuse)?;
        let sample = volume.sample().map_err(refuse)?;
        image::capacity::admit(&sample, peak).map_err(refuse)?;
        Self::admit_planned(&sample, database, growth).map_err(refuse)?;
        Ok(required)
    }

    /// Only a new mutation needs another logical growth window. Restarting
    /// a full database still requires physical first-write headroom.
    pub(in crate::server) fn replacement_fit(
        file: &CapacityFile,
        database: u64,
        growth: u64,
    ) -> Evidence<()> {
        let grown = database.checked_add(growth).ok_or(Unknown::Capacity)?;
        Self::baseline_fit(file, grown, growth).map(|_| ())
    }

    pub(in crate::server) fn can_recover(&self, plan: &RestorePlan) -> bool {
        let file = self.volume.file();
        let Some(policy) = self.policy.disposable_writer else {
            return false;
        };
        // Match the conservative pre-download bound used by restore_attempt.
        file.restore_peak(plan).is_ok()
            && plan
                .database
                .checked_add(plan.segments)
                .is_some_and(|bytes| {
                    Self::baseline_fit(file, bytes, policy.max_unarchived_bytes).is_ok()
                })
    }

    pub(in crate::server) fn check_write_space(
        &self,
        database: u64,
        growth: u64,
    ) -> Result<(), ApiError> {
        Self::replacement_fit(self.volume.file(), database, growth).map_err(|error| {
            super::super::cloud_backup::work::refusal(&error, "encrypted replacement")
        })?;
        self.check_publication_space(database, growth)
    }

    pub(in crate::server) fn check_publication_space(
        &self,
        database: u64,
        growth: u64,
    ) -> Result<(), ApiError> {
        self.volume
            .sample()
            .and_then(|sample| {
                image::capacity::admit(&sample, &publication_peak(database, growth)?)
            })
            .map_err(|error| {
                super::super::cloud_backup::work::refusal(&error, "encrypted publication")
            })
    }

    pub(in crate::server) fn open_synchronous(
        &self,
        fence: &WriterFence,
        database: Option<&Path>,
        directory: &Path,
        policy: &Policy,
    ) -> std::io::Result<super::super::backup_policy::Runtime> {
        if database != Some(self.database.as_path())
            || directory != self.backup_state
            || policy != &self.policy
            || fence.attempt().as_ref() != Some(self.work.attempt())
        {
            return Err(std::io::Error::other(
                "invalid_arguments: --archive-before-ack requires the claimed image, backup state and policy",
            ));
        }
        let sets = self.sets.clone();
        let expected = self.policy.target.clone();
        super::super::backup_policy::Runtime::open_attempt_with(
            self.backup_state.clone(),
            self.work.attempt(),
            Box::new(move |target| {
                if target != &expected {
                    return Err(ApiError::new(
                        axum::http::StatusCode::CONFLICT,
                        "writer_authority_target_mismatch",
                        "the archive target must match the claimed writer identity and stores",
                    ));
                }
                Ok(sets.clone())
            }),
        )
        .map(|runtime| runtime.with_attempt_work(self.work.clone()))
    }
}

impl PreparedImage {
    fn check_synchronous(
        &self,
        service: &Service,
        key: Option<&crate::EncryptionKey>,
        policy: &Policy,
        target: &Target,
    ) -> Result<(), String> {
        if self.keyed_policy.as_ref() != Some(policy) || &policy.target != target {
            return Err(mismatch(
                "the encrypted restore's archive policy or target changed",
            ));
        }
        let owner = service.database.try_read().map_err(|_| {
            "internal_error: cannot inspect the encrypted startup database".to_owned()
        })?;
        let db = owner
            .as_ref()
            .ok_or_else(|| mismatch("the restored database is absent"))?;
        let (Some(cipher), Some(key), Some(supplied)) = (&db.cipher, key, &service.encryption_key)
        else {
            return Err(mismatch(
                "synchronous archive requires the encrypted restore",
            ));
        };
        for candidate in [key, supplied] {
            crate::crypto::Cipher::open(candidate, &cipher.descriptor)
                .map_err(|_| mismatch("the startup key does not open the restored image"))?;
        }
        // Lineage and sequence alone do not identify the restored ciphertext.
        let (sha, bytes) = db
            .maintenance_image()
            .map_err(|_| mismatch("cannot verify the opened encrypted image"))?;
        if !self
            .attempt
            .restored_image()
            .is_some_and(|restored| restored.database_sha256 == sha && restored.bytes == bytes)
        {
            return Err(mismatch(
                "the opened encrypted image differs from the restore",
            ));
        }
        Ok(())
    }
}

/// Section 9 steps 7 to 11 and CR-S3-1 on the opened restored database:
/// claims once against the observation the restore used and installs the
/// disposable fence and its engine meter. Any failure quarantines the
/// attempt; nothing is retried or re-claimed.
pub(super) fn claim(
    service: Service,
    authority: WriterAuthority,
    mut image: PreparedImage,
    sequence: Option<u64>,
) -> Result<Service, String> {
    let WriterAuthority {
        store,
        target,
        policy,
        sets,
        encryption_key,
        ..
    } = authority;
    let Some(policy) = policy else {
        return Err(image.attempt.quarantine(NEEDS_POLICY.into(), now()));
    };
    if image.pending.is_some() && !service.archive_before_ack {
        let error =
            mismatch("the managed encrypted writer requires synchronous archive publication");
        return Err(image.attempt.quarantine(error, now()));
    }
    if service.archive_before_ack
        && let Err(error) =
            image.check_synchronous(&service, encryption_key.as_ref(), &policy, &target)
    {
        return Err(image.attempt.quarantine(error, now()));
    }
    let claimed = claim_steps(&service, store, &target, &policy, &mut image, sequence).and_then(
        |(fence, work)| {
            let service = match image.pending.take() {
                Some(writer) => service
                    .with_gateway_trust(&writer.trust)
                    .with_secret_projection(Some(writer.projection)),
                None => service,
            };
            service
                .with_writer_fence(fence)
                .map(|service| {
                    service.with_writer_attempt(ClaimedAttempt {
                        volume: work.volume.clone(),
                        work,
                        database: image.attempt.database(),
                        backup_state: image.attempt.backup_state(),
                        policy,
                        sets,
                    })
                })
                .map_err(|_| "internal_error: cannot install writer authority".to_owned())
        },
    );
    match claimed {
        Ok(service) => {
            image.claimed = true;
            Ok(service)
        }
        Err(error) => Err(image.attempt.quarantine(error, now())),
    }
}

fn claim_steps(
    service: &Service,
    store: AuthorityStore,
    target: &Target,
    policy: &Policy,
    image: &mut PreparedImage,
    sequence: Option<u64>,
) -> Result<(WriterFence, Arc<DisposableWork>), String> {
    if service.lineage != Some(image.lineage) || sequence != Some(image.sequence) {
        return Err(mismatch(
            "the opened database differs from the restored image",
        ));
    }
    barrier::reach(Barrier::AfterRestoreBeforeClaim, &image.site);
    // ITEM-007: a target a managed lifecycle operation holds stays
    // unwritable until that operation enables writes.
    let pending = match &image.pending {
        Some(writer) => Some(writer.check(&store, &image.observed, target)?),
        None => {
            Guards::of(&store)
                .check_write_enable()
                .map_err(|refusal| format!("{}: {}", refusal.code(), refusal.message()))?;
            None
        }
    };
    let objects = store.objects();
    let membership = Membership::open(
        objects.as_ref(),
        store.prefix(),
        image.observed.record.epoch,
    )?;
    // Decision 41 (P2a): the attempt's capacity record, its exact capacity
    // file and one sample of its volume taken after the restore's release,
    // is published create-only in its epoch's membership, before its claim
    // request, local or central. A volume that cannot be measured is 507; a
    // record that cannot be confirmed is 503, and other bytes already there
    // are `writer_image_attempt_exists`. Each sends no claim request and no
    // CAS, and the caller quarantines the attempt at `restored`.
    let capacity = capacity_record(image)?;
    if service.archive_before_ack {
        let restored = image
            .attempt
            .restored_image()
            .ok_or_else(|| mismatch("missing restored image"))?;
        let growth = policy
            .disposable_writer
            .ok_or(NEEDS_BUDGET)?
            .max_unarchived_bytes;
        ClaimedAttempt::admit_startup(&capacity.sample, restored.bytes, growth).map_err(
            |error| {
                image::capacity_refusal(
                    "publish the encrypted baseline and first write",
                    &error,
                    true,
                )
            },
        )?;
    }
    membership.publish_capacity(&capacity)?;
    if let Some(witness) = &pending {
        witness.confirm().map_err(restore_error)?;
    }
    // Slice C2c: the claim request is published in the history before the
    // one claim CAS. It is write-ahead: the CAS may have been sent, and a
    // request without a receipt is unresolved, neither sent nor unsent (pool
    // review 5f67da02 F2). A refusal sends no CAS.
    let request = image.history.request_claim(now())?;
    // Decision 38: its central twin, with the same bytes, in the epoch's
    // membership ledger in the authority store, still before the CAS. Other
    // bytes already there are `writer_image_attempt_exists`, and anything
    // unsettled is 503; either sends no CAS, and the caller quarantines the
    // attempt at `restored`, as for the local request.
    membership.request_claim(&request)?;
    if let Some(witness) = pending {
        witness.confirm().map_err(restore_error)?;
    }
    // The one claim: an unknown outcome is resolved by readback inside
    // `claim`, and any refusal is final for this attempt.
    let (claim, _) = store.claim(&image.observed, now()).map_err(describe)?;
    // Decision 26 I-1: encoded once, so `receipt.json` and the published
    // `claim.json` hold the same bytes.
    let receipt = image.attempt.receipt(&claim, now())?;
    let published = image::coordination_name(store.prefix(), claim.epoch, image::CLAIM_FILE);
    let record = &image.observed.record;
    let identity = AttemptIdentity {
        installation_id: record.installation_id.clone(),
        scope_id: record.scope_id.clone(),
        lineage: record.lineage.clone(),
        target: target.clone(),
        epoch: claim.epoch,
        writer_id: claim.writer_id.clone(),
        attempt: image.nonce,
    };
    let admission::Profile::Disposable { identity, budget } =
        admission::bind(Some(identity), Some(policy))?
    else {
        return Err("internal_error: a DD-009 disposable writer was bound as legacy".into());
    };
    // Decision 26 I-4: what the first head binds, the digest of the exact
    // claim receipt bytes and the Service's memory-binding generation at the
    // claim (0 under decision 27). Neither is read again after the bind.
    let linkage = ClaimLinkage {
        claim_receipt_sha256: sha_hex(receipt.bytes()),
        memory_binding_generation: service.memory_bindings.current().binding_generation(),
    };
    // S3's `open_attempt` CR and slice C2d: the archive runtime opens with
    // this same identity, through the attempt's work port over its volume's
    // ledger and its own work journal (`Service::with_writer_attempt`).
    let parts = image
        .work
        .take()
        .ok_or_else(|| "internal_error: the attempt's work port was already built".to_owned())?;
    let work = Arc::new(DisposableWork::new(
        identity.clone(),
        parts.context,
        parts.volume,
        parts.journal,
        image.attempt.backup_state().join(work::STAGING),
    ));
    let fence = WriterFence::disposable(store, claim.clone(), identity, linkage, budget)?;
    // Decision 9: ownership serves at the claim, as for a legacy writer;
    // the S3 latch keeps data, reads and readiness closed until this
    // attempt's first confirmed baseline. Startup never confirms one.
    for state in [State::Claiming, State::Recovering, State::Serving] {
        fence
            .transition(state)
            .map_err(|_| "internal_error: invalid writer startup transition".to_owned())?;
    }
    image.attempt.claimed(&receipt)?;
    super::super::log_stderr(
        "info",
        "authority",
        json!({"event":"writer_authority_claimed", "epoch":claim.epoch,
            "writer_id_prefix":&claim.writer_id[..8], "attempt":image.site.attempt})
        .to_string(),
    );
    publish_claim(objects.as_ref(), &published, receipt.bytes())?;
    {
        let mut owner = service
            .database
            .write()
            .map_err(|_| "internal_error: the startup database lock is poisoned".to_owned())?;
        let database = owner
            .as_mut()
            .ok_or_else(|| "internal_error: the startup database is not open".to_owned())?;
        fence.install_meter(database)?;
    }
    barrier::reach(Barrier::AfterClaimBeforeFirstHead, &image.site);
    Ok((fence, work))
}

/// Decision 26 I-1: publishes this attempt's claim receipt as `name` in the
/// authority store, create-only, and confirms it by an exact-bytes readback
/// whatever the write returned. Another object under the name is a
/// conflict, a refused write leaves the store unavailable, and a write or
/// readback that cannot be confirmed is unresolved. Each is final: the
/// caller quarantines the attempt before its first head.
fn publish_claim(objects: &dyn ObjectStore, name: &str, bytes: &[u8]) -> Result<(), String> {
    let refusal = |error: AuthorityError, message: String| {
        format!("{}: {message}", ApiError::from(error).code)
    };
    let store = |error: StoreError| ApiError::from(error).message;
    match objects.put(name, bytes, Cond::Create) {
        Ok(_) | Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
        Err(error) => {
            return Err(refusal(
                AuthorityError::Unavailable,
                format!("the claim receipt {name} was not written: {}", store(error)),
            ));
        }
    }
    match objects.get(name, bytes.len() as u64) {
        Ok(blob) if blob.bytes == bytes => Ok(()),
        Ok(_) | Err(StoreError::TooLarge) => Err(refusal(
            AuthorityError::Lost,
            format!("{name} holds another claim receipt"),
        )),
        Err(error) => Err(refusal(
            AuthorityError::Unresolved,
            format!(
                "the claim receipt {name} could not be confirmed: {}",
                store(error)
            ),
        )),
    }
}
