//! Candidate C: the product-generated seed installer of an encrypted create.
//!
//! [`bundle`] packs the create's published, journaled seed (its receipt,
//! pinned configuration and exact encrypted database bytes) as one
//! operation-bound ACA secret value. Writer key delivery sends it with the
//! key on the writer's one create, and the generated init container
//! ([`super::super::aca::seed_install_init`], same digest-pinned image)
//! runs `vlite-server tenant-deployment seed-install --operation <id>`
//! before the writer starts. [`install`] admits the bundle only when it is
//! this operation's, its database is exactly the receipt's bytes and opens
//! with the delivered key as the pinned configuration with the receipt's
//! lineage, and then places it create-only at the writer's database path
//! through the sealed placement ([`super::sealed`], Linux only).
//!
//! Authority is the control side's, never the installer's: the installer
//! cannot read the operation journal. Before anything is written or sent,
//! key delivery records the install as a fenced journal step ([`authorize`],
//! under the claim that seeded the create) whose request binds the writer
//! and the journaled seed; a bundle exists only for a recorded step and
//! names it ([`Authorization`]). The installer re-derives that binding from
//! the bundle and, before the database, places a create-only claim of the
//! writer's `/data` for exactly this operation, step and bundle
//! ([`claim_path`]): a mount already claimed by anything else is preserved
//! and refused with nothing written. Delivery settles the step on the
//! writer's bound readback (delivery evidence only).
//!
//! Once the seed is durably in place the installer records a completion
//! receipt binding the operation, step, writer, bundle and seed
//! ([`completion_path`]); the writer starts only after that. A main
//! container restart need not rerun init. From then on the database
//! is the writer's: a replay never places, rewrites or recreates
//! it, but admits it only while it still shows this install's identity
//! (private single-link file, delivered key, pinned configuration, seed
//! lineage), keeping and refusing anything else.
//!
//! Readiness observes the install itself, never its ARM delivery: the
//! writer reports the completion beside its pinned database path on its
//! authenticated collection listing only while the file it opened is that
//! pinned entry itself ([`served_install_report`]), and the
//! control side admits only exactly the completion of the journal's
//! authorized step for the delivered bundle ([`expected_completion`]) with
//! the seed's lineage on the live handle. The step's settlement on the
//! writer's bound readback stays delivery evidence and is not required.
//!
//! This proves no authority by itself: ACA approving the init container
//! (OD-006), the mount being the tenant's isolated share (OD-002), live
//! Secret-volume semantics and a stale ARM actuator (`update_fence_unproven`)
//! stay open, and readiness still refuses `serving_freshness_unproven`.
use super::*;
use base64::prelude::BASE64_STANDARD;

pub(in crate::server::tenant_provisioning) const BUNDLE_SCHEMA: &str =
    "vlite.tenant-seed-install-bundle/2";
const CLAIM_SCHEMA: &str = "vlite.tenant-seed-install-claim/1";
const COMPLETION_SCHEMA: &str = "vlite.tenant-seed-install-completion/1";
/// The journal action of an install authorization (one per operation).
const INSTALL: &str = "seed-install";

pub(in crate::server::tenant_provisioning) fn installation_id(intent: &Intent) -> String {
    sha256_hex(
        format!(
            "vlite.seed-installation/1\0{}\0{}",
            intent.operation_id, intent.request_digest
        )
        .as_bytes(),
    )[..16]
        .to_owned()
}

/// Snapshot both versioned objects. Neither an epoch nor a database lineage
/// alone binds the archive to the operation that installed the writer.
pub(in crate::server::tenant_provisioning) fn archive_witness(
    store: &AuthorityStore,
    create: &Intent,
    lineage: u64,
) -> Result<(authority::Observed, String), ApiError> {
    let (owner, etag) = cloud_backup::Sets::read_owner(&*store.objects(), store.prefix())?
        .ok_or_else(proof_refused)?;
    let observed = store.read()?;
    if etag.trim().is_empty()
        || observed.etag.trim().is_empty()
        || owner != installation_id(create)
        || observed.record.installation_id != owner
        || observed.record.scope_id != create.tenant_id
        || observed.record.writer_profile.is_some()
        || observed.record.phase != authority::Phase::Serving
        || observed.record.lineage != cloud_backup::lineage_hex(lineage)
    {
        return Err(proof_refused());
    }
    Ok((observed, etag))
}

/// The fenced journal step that authorized an install: the attempt that
/// recorded it, its sequence, and its request digest binding the writer and
/// the journaled seed ([`request_digest`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct Authorization {
    attempt: String,
    step: u64,
    writer: String,
    request_digest: String,
}

/// The install request of `operation_id` for `writer` and `receipt`.
fn request_digest(operation_id: &str, writer: &str, receipt: &SeedReceipt) -> String {
    sha256_hex(
        format!(
            "vlite.seed-install/1\0{operation_id}\0{}\0{:016x}\0{}\0{}",
            writer.to_ascii_lowercase(),
            receipt.lineage,
            receipt.database_digest,
            receipt.configuration_digest,
        )
        .as_bytes(),
    )
}

fn install_action(operation_id: &str, writer: &str, receipt: &SeedReceipt) -> Action {
    Action {
        resource: INSTALL.to_owned(),
        operation: INSTALL.to_owned(),
        request_digest: request_digest(operation_id, writer, receipt),
        destructive: false,
    }
}

pub(super) fn seeded(journal: &Journal, manifest: &HandoffManifest, fence: &Fence) -> bool {
    let Some(seed) = journal.steps.first() else {
        return false;
    };
    let receipt = &manifest.receipt;
    !journal.closed
        && journal.operation_id == manifest.operation_id
        && journal.attempt.as_ref() == Some(&fence.attempt)
        && journal.fence == fence.epoch
        && seed.sequence == 1
        && seed.attempt == fence.attempt
        && seed.arm_operation.is_none()
        && seed.action == seed_action(&receipt.database_digest)
        && matches!(&seed.outcome, StepOutcome::Settled { observed } if observed == &seed_observed(&receipt.seed()))
}

/// A failed bootstrap can leave its exact authorization behind without
/// consuming the delivery intent. No other action can be resumed this way.
pub(in crate::server::tenant_provisioning) fn can_dispatch(
    journal: &Journal,
    manifest: &HandoffManifest,
    fence: &Fence,
) -> bool {
    seeded(journal, manifest, fence)
        && match &journal.steps[1..] {
            [] => true,
            [step] if step.sequence == 2 && step.arm_operation.is_none() => {
                unresolved(
                    journal,
                    &manifest.operation_id,
                    &manifest.destination.writer,
                    &manifest.receipt,
                ) == Some(2)
            }
            _ => false,
        }
}

/// The step of `journal` recording exactly this install, if any.
fn authorization(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
) -> Option<(Authorization, StepOutcome)> {
    let action = install_action(operation_id, writer, receipt);
    let mut installs = journal
        .steps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.action.resource == INSTALL);
    let (index, s) = installs.next()?;
    if installs.next().is_some()
        || s.action != action
        || s.sequence != index as u64 + 1
        || s.arm_operation.is_some()
    {
        return None;
    }
    Some((
        Authorization {
            attempt: s.attempt.clone(),
            step: s.sequence,
            writer: writer.to_ascii_lowercase(),
            request_digest: action.request_digest.clone(),
        },
        s.outcome.clone(),
    ))
}

pub(super) fn unauthorized() -> ApiError {
    conflict(
        "seed_install_unauthorized",
        "no install of this operation's journaled seed into this writer is recorded under its claim; nothing is sent",
    )
}

/// Records the install of `operation_id`'s published `receipt` into
/// `writer` as a step of its journal under `fence`, before any intent,
/// bundle or ARM request exists. Refused unless `fence` still holds the
/// open operation and its journal records exactly this seed; a replay
/// returns the recorded step's [`Decision`] (never a second step), and a
/// different uncertain step refuses (`prior_action_unknown`).
pub(in crate::server::tenant_provisioning) fn authorize(
    ops: &Operations,
    fence: &Fence,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
) -> Result<Decision, ApiError> {
    ops.holds(operation_id, fence)?;
    if recorded_seed(&ops.journal(operation_id)?) != Some(receipt.seed()) {
        return Err(unauthorized());
    }
    ops.record_fenced(
        operation_id,
        fence,
        &install_action(operation_id, writer, receipt),
    )
}

/// The observation a settled install step records: the bundle delivered.
pub(in crate::server::tenant_provisioning) fn observed(bundle: &[u8]) -> String {
    format!("bundle sha256:{}", sha256_hex(bundle))
}

/// Only an existing, unresolved install can be settled by background readback.
/// Unlike `authorize`, this never appends a step.
pub(super) fn unresolved(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
) -> Option<u64> {
    let (auth, outcome) = authorization(journal, operation_id, writer, receipt)?;
    (!journal.closed
        && journal.attempt.as_ref() == Some(&auth.attempt)
        && outcome == StepOutcome::Uncertain {})
    .then_some(auth.step)
}

/// Whether `journal` settled the install of `receipt` into `writer` to
/// exactly `bundle` (as [`observed`]): delivery evidence of the writer's
/// bound readback, never proof the installer ran.
pub(in crate::server::tenant_provisioning) fn settled(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
    bundle: &[u8],
) -> bool {
    matches!(
        authorization(journal, operation_id, writer, receipt),
        Some((_, StepOutcome::Settled { observed: o })) if o == observed(bundle)
    )
}

/// The claim [`install`] places beside `target` before the database.
pub(in crate::server::tenant_provisioning) fn claim_path(target: &Path) -> Option<PathBuf> {
    let name = target.file_name()?.to_str()?;
    Some(target.with_file_name(format!("{name}.install-claim.json")))
}

/// Why the install interlock was not taken.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug)]
pub(in crate::server) enum Interlock {
    /// Still held by the other side when the bounded wait ended: nothing
    /// is shown either way.
    Busy,
    /// The marker is not a private single-link regular file (or was
    /// replaced while being locked): never followed, locked or changed.
    Unsafe,
    /// The marker could not be opened, inspected or locked.
    Failed(std::io::Error),
}

/// A held install interlock, released on drop.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(in crate::server) struct InterlockGuard {
    file: std::fs::File,
}

impl Drop for InterlockGuard {
    fn drop(&mut self) {
        // Explicit, so a lock inherited by a concurrent fork is released too.
        let _ = self.file.unlock();
    }
}

/// How long a completed install's replay waits out a maintenance run's
/// file operations, and a maintenance run a replay's verification. A
/// timeout shows nothing and is retriable on either side.
#[cfg(target_os = "linux")]
const REPLAY_WAIT: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 1_000 } else { 10_000 });
#[cfg(target_os = "linux")]
const MAINTENANCE_WAIT: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 1_000 } else { 30_000 });

/// Locks the existing install claim at `marker` (an advisory `flock`,
/// shared or exclusive), waiting at most `wait`. Nothing is created,
/// written or followed: `None` when there is no marker, and `Unsafe` unless
/// the opened file is a private single-link regular file that `marker`
/// still names once locked.
#[cfg(target_os = "linux")]
fn lock_marker(
    marker: &Path,
    exclusive: bool,
    wait: std::time::Duration,
) -> Result<Option<InterlockGuard>, Interlock> {
    use std::os::unix::fs::MetadataExt;
    let file = match open_unfollowed(marker, exclusive) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::EISDIR)) => {
            return Err(Interlock::Unsafe);
        }
        Err(error) => return Err(Interlock::Failed(error)),
    };
    let safe = |file: &std::fs::File| -> Result<(u64, u64), Interlock> {
        let meta = file.metadata().map_err(Interlock::Failed)?;
        let facts = facts(file).map_err(Interlock::Failed)?;
        if !meta.file_type().is_file() || facts.links != 1 || facts.private != Some(true) {
            return Err(Interlock::Unsafe);
        }
        Ok(facts.id)
    };
    let id = safe(&file)?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        let locked = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match locked {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(Interlock::Busy),
            Err(std::fs::TryLockError::Error(error)) => return Err(Interlock::Failed(error)),
        }
    }
    let guard = InterlockGuard { file };
    // The lock binds the opened file: the marker must still name it.
    match std::fs::symlink_metadata(marker) {
        Ok(meta) if meta.file_type().is_file() && (meta.dev(), meta.ino()) == id => {}
        Ok(_) => return Err(Interlock::Unsafe),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Interlock::Unsafe);
        }
        Err(error) => return Err(Interlock::Failed(error)),
    }
    safe(&guard.file)?;
    Ok(Some(guard))
}

/// The maintenance side of the install interlock for `database`: exclusive
/// on its existing install claim, so no completed install's replay verifies
/// the database while maintenance inspects, compacts or replaces it, and
/// waiting (bounded) for one that is. `None` without a claim (a database
/// no seed install placed; off Linux, where the installer never runs):
/// nothing is taken and maintenance is unchanged.
pub(in crate::server) fn maintenance_interlock(
    database: &Path,
) -> Result<Option<InterlockGuard>, Interlock> {
    #[cfg(target_os = "linux")]
    if let Some(marker) = claim_path(database) {
        return lock_marker(&marker, true, MAINTENANCE_WAIT);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = database;
    Ok(None)
}

/// The replay side: shared on this install's claim at `claim_path`, which
/// must still hold exactly `claim`. Busy (a maintenance run is moving the
/// database) or failed is retriable `seed_install_failed`; an unsafe or
/// different claim is kept and refused.
#[cfg(target_os = "linux")]
fn replay_interlock(claim_path: &Path, claim: &[u8]) -> Result<InterlockGuard, ApiError> {
    let guard = match lock_marker(claim_path, false, REPLAY_WAIT) {
        Ok(Some(guard)) => guard,
        Err(Interlock::Unsafe) => return Err(install_conflict()),
        Ok(None) | Err(Interlock::Busy | Interlock::Failed(_)) => return Err(install_failed()),
    };
    match read_capped(&guard.file, claim.len() as u64) {
        Ok(Some(bytes)) if bytes == claim => Ok(guard),
        Ok(_) => Err(install_conflict()),
        Err(_) => Err(install_failed()),
    }
}
/// The largest bundle (JSON text) a seed install secret may carry.
pub(in crate::server::tenant_provisioning) const MAX_BUNDLE: usize = 64 * 1024;
/// The fixed paths of the generated installer: the bundle's Secret volume
/// file and the writer's database on its own `/data` mount.
pub(in crate::server::tenant_provisioning) const BUNDLE_PATH: &str = "/run/vlite-seed/bundle.json";
pub(in crate::server::tenant_provisioning) const DATA_DIR: &str = "/data";
pub(in crate::server::tenant_provisioning) const DATABASE_PATH: &str = "/data/vectors.vlite";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: String,
    authorization: Authorization,
    receipt: SeedReceipt,
    dimensions: usize,
    secret_ref: String,
    initialization: String,
    database_base64: String,
}

fn bundle_invalid() -> ApiError {
    conflict(
        "seed_install_bundle_invalid",
        "the seed install bundle is not exactly this operation's verified seed for the delivered key; nothing was installed",
    )
}

/// The install bundle of create `operation_id`: its [`published`] seed,
/// read back from the handoff and checked against the receipt, for an
/// encrypted create only, naming the journal step that authorized its
/// install into the published writer ([`authorize`]); without one it is
/// refused `seed_install_unauthorized`. Refused when the seed exceeds
/// [`MAX_BUNDLE`].
pub(in crate::server::tenant_provisioning) fn bundle(
    ops: &Operations,
    handoff: &Handoff,
    operation_id: &str,
) -> Result<Vec<u8>, ApiError> {
    let manifest = published(ops, handoff, operation_id)?;
    let writer = &manifest.destination.writer;
    let (authorization, _) = authorization(
        &ops.journal(operation_id)?,
        operation_id,
        writer,
        &manifest.receipt,
    )
    .ok_or_else(unauthorized)?;
    let config = SeedConfig::from_loaded(&ops.load(operation_id)?)?;
    let Encryption::SecretReference(secret_ref) = &config.encryption else {
        return Err(unsupported(
            "a seed install bundle is generated only for an encrypted create",
        ));
    };
    let database = handoff.database(&manifest)?;
    if sha256_hex(&database) != manifest.receipt.database_digest
        || manifest.receipt.configuration_digest != config.digest()
    {
        return Err(handoff_unverified());
    }
    let bytes = serde_json::to_vec(&Bundle {
        schema: BUNDLE_SCHEMA.to_owned(),
        authorization,
        receipt: manifest.receipt,
        dimensions: config.dimensions,
        secret_ref: secret_ref.clone(),
        initialization: config.initialization.clone(),
        database_base64: BASE64_STANDARD.encode(&database),
    })
    .expect("serializing to memory cannot fail");
    if bytes.len() > MAX_BUNDLE {
        return Err(unsupported(
            "the seed database is too large for an install bundle",
        ));
    }
    Ok(bytes)
}

/// How [`install`] completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) enum Outcome {
    /// The seed was placed (or an interrupted install's seed found exactly
    /// in place) and then the completion receipt recorded.
    Placed(Placement),
    /// The install had completed: the writer's database was left untouched
    /// and shown to still be this install's (see [`install`]).
    Restarted,
}

/// What [`install`] did, for which seed, and the digest of its completion
/// receipt ([`completion_path`]).
#[derive(Debug)]
pub(in crate::server::tenant_provisioning) struct Installed {
    pub(in crate::server::tenant_provisioning) outcome: Outcome,
    pub(in crate::server::tenant_provisioning) receipt: SeedReceipt,
    pub(in crate::server::tenant_provisioning) completion_digest: String,
}

/// The 32 key bytes of exactly 64 lowercase hex characters.
fn key_bytes(hex: &str) -> Option<[u8; 32]> {
    if !is_hex(hex, 64) || hex.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, pair) in hex.as_bytes().chunks(2).enumerate() {
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        key[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(key)
}

/// Reads the bundle file at `path`: a link is followed (an ACA Secret
/// volume projects its files through links), but the opened file must be
/// a regular file of at most [`MAX_BUNDLE`] bytes.
fn read_bundle(path: &Path) -> Result<Vec<u8>, ApiError> {
    let file = std::fs::File::open(path).map_err(|_| bundle_invalid())?;
    match file.metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BUNDLE as u64 => {}
        _ => return Err(bundle_invalid()),
    }
    read_capped(file, MAX_BUNDLE as u64)
        .ok()
        .flatten()
        .ok_or_else(bundle_invalid)
}

/// Verifies the bundle at `bundle_path` for `operation_id` and the
/// delivered `key_hex`, claims `dir` for it, places its database
/// create-only at `target` and then, durably, its completion receipt
/// ([`completion_path`]). Before the completion, a replay whose target
/// holds exactly the seed is [`Placement::Matched`], and any other existing
/// or partial target is kept and refused (`seed_install_conflict`). After
/// it, a replay never writes the database: it is [`Outcome::Restarted`]
/// only when the database still shows this install's identity (see
/// `keeps_identity`), and is otherwise kept and refused, as is a different
/// completion. Refused before any write unless the bundle verifies
/// completely.
pub(in crate::server::tenant_provisioning) fn install(
    bundle_path: &Path,
    dir: &Path,
    target: &Path,
    operation_id: &str,
    key_hex: &str,
) -> Result<Installed, ApiError> {
    if !is_hex(operation_id, 32) {
        return Err(invalid("operation ID is invalid"));
    }
    let mut raw = key_bytes(key_hex).ok_or_else(|| {
        conflict(
            "seed_key_unavailable",
            "the installer needs the delivered key as 64 lowercase hex characters",
        )
    })?;
    let key = EncryptionKey::from_bytes(raw);
    crate::crypto::wipe(&mut raw);
    let raw_bundle = read_bundle(bundle_path)?;
    let bundle: Bundle = serde_json::from_slice(&raw_bundle).map_err(|_| bundle_invalid())?;
    let config = SeedConfig {
        dimensions: bundle.dimensions,
        encryption: Encryption::SecretReference(bundle.secret_ref.clone()),
        initialization: bundle.initialization.clone(),
    };
    let bound = aca::seed_key_reference(operation_id).ok();
    let authorized = &bundle.authorization;
    if bundle.schema != BUNDLE_SCHEMA
        || !text(&authorized.attempt)
        || authorized.step == 0
        || !text(&authorized.writer)
        || authorized.writer != authorized.writer.to_ascii_lowercase()
        || authorized.request_digest
            != request_digest(operation_id, &authorized.writer, &bundle.receipt)
        || bundle.receipt.schema != RECEIPT_SCHEMA
        || bundle.receipt.operation_id != operation_id
        || bound.as_deref() != Some(bundle.secret_ref.as_str())
        || SeedConfig::validate_choices(config.dimensions, &config.encryption).is_err()
        || !is_hex(&config.initialization, 64)
        || config.digest() != bundle.receipt.configuration_digest
    {
        return Err(bundle_invalid());
    }
    let database = BASE64_STANDARD
        .decode(&bundle.database_base64)
        .map_err(|_| bundle_invalid())?;
    if sha256_hex(&database) != bundle.receipt.database_digest
        || inspect(database.clone(), &config, Some(&key)).ok() != Some(bundle.receipt.lineage)
    {
        return Err(bundle_invalid());
    }
    // Claim `/data` for exactly this authorized bundle before the database.
    // A target without this claim was not placed by an install of this
    // bundle (the claim always precedes it): kept and refused, nothing
    // written. A different claim is kept and refused by the create-only
    // placement, the database untouched.
    let claim_path = claim_path(target).ok_or_else(install_failed)?;
    let claim = serde_json::to_vec(&json!({
        "schema": CLAIM_SCHEMA,
        "operation_id": operation_id,
        "attempt": authorized.attempt,
        "step": authorized.step,
        "writer": authorized.writer,
        "request_digest": authorized.request_digest,
        "bundle_digest": sha256_hex(&raw_bundle),
    }))
    .expect("serializing to memory cannot fail");
    let present = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    if present(target) && !present(&claim_path) {
        return Err(install_conflict());
    }
    place_installed(dir, &claim_path, &claim)?;
    // Held to the end: a maintenance run (exclusive on the claim) never
    // inspects, compacts or moves the database while this replay verifies
    // it, and this replay never sees its move gap as a missing database.
    #[cfg(target_os = "linux")]
    let _interlock = replay_interlock(&claim_path, &claim)?;
    let completion_path = completion_path(target).ok_or_else(install_failed)?;
    let completion = completion(operation_id, authorized, &raw_bundle, &bundle.receipt);
    // A completed install's replay (every later start of the writer's
    // revision): the database is the writer's now and is never placed,
    // rewritten or recreated, only shown to still be this install's.
    match inspect_install(&completion_path, &completion, None)? {
        Found::Exact => {
            keeps_identity(target, &config, &key, bundle.receipt.lineage)?;
            return Ok(Installed {
                outcome: Outcome::Restarted,
                receipt: bundle.receipt,
                completion_digest: sha256_hex(&completion),
            });
        }
        Found::Refused => return Err(install_conflict()),
        Found::Absent => {}
    }
    // Not completed: the writer has never started on this mount (it starts
    // only after this init succeeds, which is after the completion is
    // durable), so the target is absent or exactly the seed (an interrupted
    // install); anything else is kept and refused.
    let placement = place_installed(dir, target, &database)?;
    place_installed(dir, &completion_path, &completion)?;
    Ok(Installed {
        outcome: Outcome::Placed(placement),
        receipt: bundle.receipt,
        completion_digest: sha256_hex(&completion),
    })
}

/// Shows that the writer's database at `target`, possibly evolved since the
/// install completed, is still this install's: a private single-link
/// regular file (never followed) that opens read-only with the delivered
/// `key` as the pinned configuration with the seed's `lineage`. Nothing is
/// written. A database held by a running writer is `seed_install_failed`
/// (retriable); one that is absent, foreign, re-keyed, re-lineaged (an
/// offline compaction makes a new lineage) or does not open cleanly (an
/// incomplete tail the writer would refuse too) is kept and refused.
fn keeps_identity(
    target: &Path,
    config: &SeedConfig,
    key: &EncryptionKey,
    lineage: u64,
) -> Result<(), ApiError> {
    let shown = || -> Result<(u64, u64), ApiError> {
        match std::fs::symlink_metadata(target) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => return Err(install_conflict()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(install_conflict());
            }
            Err(_) => return Err(install_failed()),
        }
        let file = open_unfollowed(target, false).map_err(|_| install_failed())?;
        let meta = file.metadata().map_err(|_| install_failed())?;
        let facts = facts(&file).map_err(|_| install_failed())?;
        if !meta.file_type().is_file() || facts.links != 1 || facts.private != Some(true) {
            return Err(install_conflict());
        }
        Ok(facts.id)
    };
    let before = shown()?;
    let db = match Database::open_read_only_encrypted(target, key) {
        Ok(db) => db,
        Err(crate::Error::Locked | crate::Error::Io(_)) => return Err(install_failed()),
        Err(_) => return Err(install_conflict()),
    };
    if db.lineage() != Some(lineage)
        || db.dimensions() != config.dimensions
        || !db.is_encrypted()
        || db.has_commit_timestamps()
    {
        return Err(install_conflict());
    }
    drop(db);
    // The file opened is the file shown: not replaced in between.
    if shown()? != before {
        return Err(install_conflict());
    }
    Ok(())
}

/// The completion receipt [`install`] places beside `target` once the seed
/// is durably in place, and before the writer can start.
pub(in crate::server::tenant_provisioning) fn completion_path(target: &Path) -> Option<PathBuf> {
    let name = target.file_name()?.to_str()?;
    Some(target.with_file_name(format!("{name}.install-complete.json")))
}

/// The exact completion receipt of the install of `bundle` (raw bytes)
/// authorized by `authorized` for `operation_id`'s seed `receipt`. The
/// installer and the control side derive the same bytes.
fn completion(
    operation_id: &str,
    authorized: &Authorization,
    bundle: &[u8],
    receipt: &SeedReceipt,
) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": COMPLETION_SCHEMA,
        "operation_id": operation_id,
        "attempt": authorized.attempt,
        "step": authorized.step,
        "writer": authorized.writer,
        "request_digest": authorized.request_digest,
        "bundle_digest": sha256_hex(bundle),
        "lineage": receipt.lineage,
        "database_digest": receipt.database_digest,
    }))
    .expect("serializing to memory cannot fail")
}

/// The exact completion receipt the install of `receipt` into `writer`,
/// authorized by `journal`'s step (whatever its settlement), writes for
/// `bundle`; `None` without that step. Readiness requires the live writer
/// to report exactly these bytes ([`seed_install_report`]).
pub(in crate::server::tenant_provisioning) fn expected_completion(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
    bundle: &[u8],
) -> Option<Vec<u8>> {
    authorization(journal, operation_id, writer, receipt)
        .map(|(authorized, _)| completion(operation_id, &authorized, bundle, receipt))
}

/// The largest completion receipt a writer reports.
const MAX_COMPLETION: u64 = 4 * 1024;

/// What a writer serving the database it opened at `database` (with that
/// open handle's `lineage` and encryption) reports of its seed install on
/// its authenticated collection listing: the exact completion receipt
/// beside it (a private single-link regular file, never followed, of this
/// schema and recording that same lineage), base64, with the lineage.
/// `None` (nothing reported) for a plaintext or lineage-less database or
/// any other file. The report proves nothing by itself; the control side
/// admits only the exact receipt of its authorized install
/// ([`expected_completion`]) for its seed's lineage.
pub(in crate::server::tenant_provisioning) fn seed_install_report(
    database: &Path,
    lineage: Option<u64>,
    encrypted: bool,
) -> Option<Value> {
    let lineage = lineage.filter(|_| encrypted)?;
    let path = completion_path(database)?;
    if !std::fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let file = open_unfollowed(&path, false).ok()?;
    let meta = file.metadata().ok()?;
    let facts = facts(&file).ok()?;
    if !meta.file_type().is_file()
        || meta.len() > MAX_COMPLETION
        || facts.links != 1
        || facts.private == Some(false)
    {
        return None;
    }
    let bytes = read_capped(&file, MAX_COMPLETION).ok()??;
    let recorded: Value = serde_json::from_slice(&bytes).ok()?;
    if recorded.get("schema")?.as_str()? != COMPLETION_SCHEMA
        || recorded.get("lineage")?.as_u64()? != lineage
    {
        return None;
    }
    Some(json!({
        "completion_base64": BASE64_STANDARD.encode(&bytes),
        "database_lineage": lineage,
    }))
}

/// The [`seed_install_report`] of the database `db` the server opened, only
/// when that open file is the installer's `pinned` target itself: the
/// entry at `pinned`, never followed, is a regular file with the open
/// handle's device and inode. Any other database (a copy or reader file
/// with the same key and lineage, a later or compacted generation at
/// another path, a replaced or linked pinned entry, an in-memory database)
/// reports nothing.
pub(in crate::server::tenant_provisioning) fn served_install_report(
    pinned: &Path,
    db: &Database,
) -> Option<Value> {
    let crate::Backing::Disk(opened) = &db.file.0 else {
        return None;
    };
    if !is_opened_file(pinned, opened) {
        return None;
    }
    seed_install_report(pinned, db.lineage(), db.is_encrypted())
}

#[cfg(unix)]
pub(in crate::server) fn is_opened_file(pinned: &Path, opened: &std::fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(entry), Ok(open)) = (std::fs::symlink_metadata(pinned), opened.metadata()) else {
        return false;
    };
    entry.file_type().is_file() && entry.dev() == open.dev() && entry.ino() == open.ino()
}

#[cfg(not(unix))]
pub(in crate::server) fn is_opened_file(_: &Path, _: &std::fs::File) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn place_installed(dir: &Path, target: &Path, bytes: &[u8]) -> Result<Placement, ApiError> {
    super::sealed::place_sealed(dir, target, bytes)
}

#[cfg(not(target_os = "linux"))]
fn place_installed(_: &Path, _: &Path, _: &[u8]) -> Result<Placement, ApiError> {
    Err(install_unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tenant_provisioning::seed_tests::private_dir;

    const OP: &str = "0123456789abcdef0123456789abcdef";
    const WRITER: &str =
        "/subscriptions/s/resourcegroups/rg/providers/microsoft.app/containerapps/writer";
    const EMPTY: &[u8] = br#"{"mode":"empty"}"#;

    fn key_hex(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    fn config() -> SeedConfig {
        let reference = aca::seed_key_reference(OP).unwrap();
        SeedConfig::new(3, Encryption::SecretReference(reference), EMPTY).unwrap()
    }

    /// An encrypted seed of `OP` made under key byte 7, as its bundle JSON.
    fn fixture() -> Value {
        let dir = private_dir();
        let config = config();
        let receipt = seed(
            dir.path(),
            OP,
            &config,
            Some(&EncryptionKey::from_bytes([7; 32])),
        )
        .unwrap();
        let database = std::fs::read(dir.path().join(format!("{OP}.vlite"))).unwrap();
        serde_json::to_value(Bundle {
            schema: BUNDLE_SCHEMA.into(),
            authorization: Authorization {
                attempt: "admin-seed".into(),
                step: 2,
                writer: WRITER.into(),
                request_digest: request_digest(OP, WRITER, &receipt),
            },
            receipt,
            dimensions: config.dimensions,
            secret_ref: aca::seed_key_reference(OP).unwrap(),
            initialization: config.initialization.clone(),
            database_base64: BASE64_STANDARD.encode(database),
        })
        .unwrap()
    }

    fn run(bundle: &[u8], operation: &str, key: &str) -> Result<Installed, ApiError> {
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        let result = install(&path, data.path(), &target, operation, key);
        if result.is_err() {
            assert!(!target.exists(), "a refused install writes nothing");
            assert!(!claim_path(&target).unwrap().exists(), "nor claims");
        }
        result
    }

    #[test]
    fn an_empty_encrypted_seed_fits_one_install_secret() {
        let bytes = serde_json::to_vec(&fixture()).unwrap();
        assert!(bytes.len() < MAX_BUNDLE / 4, "{} bytes", bytes.len());
    }

    #[test]
    fn only_this_operations_exact_seed_for_the_delivered_key_is_admitted() {
        let valid = fixture();
        let mut refused: Vec<(Vec<u8>, &str, String, &str)> = vec![
            // Another operation, key or key encoding.
            (
                valid.to_string().into(),
                "fedcba9876543210fedcba9876543210",
                key_hex(7),
                "seed_install_bundle_invalid",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(8),
                "seed_install_bundle_invalid",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(0xab).to_uppercase(),
                "seed_key_unavailable",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(7)[..62].into(),
                "seed_key_unavailable",
            ),
            (
                valid.to_string().into(),
                "not-an-operation",
                key_hex(7),
                "operation_request_invalid",
            ),
            // Not JSON, too large.
            (b"{".to_vec(), OP, key_hex(7), "seed_install_bundle_invalid"),
            (
                vec![b' '; MAX_BUNDLE + 1],
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ),
        ];
        let edits: Vec<(&str, Value)> = vec![
            ("schema", json!("vlite.tenant-seed-install-bundle/1")),
            ("dimensions", json!(4)),
            ("secret_ref", json!("other-key-g1@1")),
            ("initialization", json!("0".repeat(64))),
            ("database_base64", json!("not base64")),
            ("extra", json!(1)),
        ];
        for (field, value) in edits {
            let mut bundle = valid.clone();
            bundle[field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        // An authorization that does not name this very install request.
        for (field, value) in [
            ("request_digest", json!("0".repeat(64))),
            ("writer", json!(WRITER.to_ascii_uppercase())),
            ("writer", json!(format!("{WRITER}2"))),
            ("step", json!(0)),
            ("attempt", json!("")),
            ("extra", json!(1)),
        ] {
            let mut bundle = valid.clone();
            bundle["authorization"][field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        let mut bundle = valid.clone();
        bundle.as_object_mut().unwrap().remove("authorization");
        refused.push((
            bundle.to_string().into(),
            OP,
            key_hex(7),
            "seed_install_bundle_invalid",
        ));
        for (field, value) in [
            ("operation_id", json!("fedcba9876543210fedcba9876543210")),
            ("database_digest", json!("0".repeat(64))),
            (
                "lineage",
                json!(valid["receipt"]["lineage"].as_u64().unwrap() ^ 1),
            ),
            ("configuration_digest", json!("0".repeat(64))),
        ] {
            let mut bundle = valid.clone();
            bundle["receipt"][field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        // Bytes that are not the receipt's database.
        let mut database = BASE64_STANDARD
            .decode(valid["database_base64"].as_str().unwrap())
            .unwrap();
        let last = database.len() - 1;
        database[last] ^= 1;
        let mut bundle = valid.clone();
        bundle["database_base64"] = json!(BASE64_STANDARD.encode(&database));
        refused.push((
            bundle.to_string().into(),
            OP,
            key_hex(7),
            "seed_install_bundle_invalid",
        ));
        for (i, (bundle, operation, key, code)) in refused.into_iter().enumerate() {
            let error = run(&bundle, operation, &key).unwrap_err();
            assert_eq!(error.code, code, "case {i}: {}", error.message);
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_verified_bundle_is_never_placed_off_linux() {
        let bundle = fixture().to_string();
        assert_eq!(
            run(bundle.as_bytes(), OP, &key_hex(7)).unwrap_err().code,
            "seed_install_unavailable"
        );
    }

    /// The writer reports exactly the installed completion of its own
    /// encrypted database's lineage, and nothing for a plaintext or
    /// lineage-less database or any other, linked, oversized, public or
    /// differently recorded file.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_writer_reports_only_its_installed_completion() {
        use std::os::unix::fs::PermissionsExt;
        let valid = fixture();
        let lineage = valid["receipt"]["lineage"].as_u64().unwrap();
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, valid.to_string()).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        let receipt = completion_path(&target).unwrap();
        let installed = std::fs::read(&receipt).unwrap();

        let report = seed_install_report(&target, Some(lineage), true).unwrap();
        assert_eq!(
            report,
            json!({
                "completion_base64": BASE64_STANDARD.encode(&installed),
                "database_lineage": lineage,
            })
        );
        assert_eq!(seed_install_report(&target, Some(lineage + 1), true), None);
        assert_eq!(seed_install_report(&target, Some(lineage), false), None);
        assert_eq!(seed_install_report(&target, None, true), None);
        let elsewhere = private_dir();
        let absent = elsewhere.path().join("vectors.vlite");
        assert_eq!(seed_install_report(&absent, Some(lineage), true), None);

        // A second link, a symlink, a public file, an oversized or
        // differently recorded receipt is never reported.
        let link = elsewhere.path().join("link");
        std::fs::hard_link(&receipt, &link).unwrap();
        assert_eq!(seed_install_report(&target, Some(lineage), true), None);
        std::fs::remove_file(&link).unwrap();
        assert!(seed_install_report(&target, Some(lineage), true).is_some());

        let write = |bytes: &[u8], mode: u32| {
            let other = private_dir();
            let database = other.path().join("vectors.vlite");
            let file = completion_path(&database).unwrap();
            std::fs::write(&file, bytes).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            let reported = seed_install_report(&database, Some(lineage), true);
            (other, reported)
        };
        assert!(write(&installed, 0o600).1.is_some());
        assert_eq!(write(&installed, 0o644).1, None);
        let mut recorded: Value = serde_json::from_slice(&installed).unwrap();
        recorded["schema"] = json!("vlite.other/1");
        assert_eq!(write(recorded.to_string().as_bytes(), 0o600).1, None);
        let mut recorded: Value = serde_json::from_slice(&installed).unwrap();
        recorded["lineage"] = json!(lineage + 1);
        assert_eq!(write(recorded.to_string().as_bytes(), 0o600).1, None);
        let mut padded = installed.clone();
        padded.resize(MAX_COMPLETION as usize + 1, b' ');
        assert_eq!(write(&padded, 0o600).1, None);
        assert_eq!(write(b"not json", 0o600).1, None);

        let other = private_dir();
        let database = other.path().join("vectors.vlite");
        std::os::unix::fs::symlink(&receipt, completion_path(&database).unwrap()).unwrap();
        assert_eq!(seed_install_report(&database, Some(lineage), true), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_verified_bundle_is_placed_once_replayed_and_never_overwrites() {
        let valid = fixture();
        let bundle = valid.to_string();
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, &bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        let first = install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        assert_eq!(first.outcome, Outcome::Placed(Placement::Created));
        let database = BASE64_STANDARD
            .decode(valid["database_base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), database);
        assert_eq!(first.receipt.operation_id, OP);
        let again = install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        assert_eq!(again.outcome, Outcome::Restarted);
        assert_eq!(again.completion_digest, first.completion_digest);
        assert_eq!(std::fs::read(&target).unwrap(), database);

        // The completion names exactly this authorized bundle and seed.
        let completion = std::fs::read(completion_path(&target).unwrap()).unwrap();
        assert_eq!(first.completion_digest, sha256_hex(&completion));
        let completion: Value = serde_json::from_slice(&completion).unwrap();
        assert_eq!(completion["schema"], COMPLETION_SCHEMA);
        assert_eq!(completion["operation_id"], OP);
        assert_eq!(completion["step"], valid["authorization"]["step"]);
        assert_eq!(
            completion["bundle_digest"],
            json!(sha256_hex(bundle.as_bytes()))
        );
        assert_eq!(completion["lineage"], valid["receipt"]["lineage"]);
        assert_eq!(
            completion["database_digest"],
            valid["receipt"]["database_digest"]
        );

        // The claim names exactly this authorized bundle.
        let claim: Value =
            serde_json::from_slice(&std::fs::read(claim_path(&target).unwrap()).unwrap()).unwrap();
        assert_eq!(claim["operation_id"], OP);
        assert_eq!(claim["step"], valid["authorization"]["step"]);
        assert_eq!(
            claim["request_digest"],
            valid["authorization"]["request_digest"]
        );
        assert_eq!(claim["bundle_digest"], json!(sha256_hex(bundle.as_bytes())));

        // Any other existing target, even exactly these bytes, without this
        // claim is kept and refused, and nothing is claimed.
        for occupant in [b"foreign".to_vec(), database.clone()] {
            let other = private_dir();
            let occupied = other.path().join("vectors.vlite");
            std::fs::write(&occupied, &occupant).unwrap();
            assert_eq!(
                install(&path, other.path(), &occupied, OP, &key_hex(7))
                    .unwrap_err()
                    .code,
                "seed_install_conflict"
            );
            assert_eq!(std::fs::read(&occupied).unwrap(), occupant);
            assert!(!claim_path(&occupied).unwrap().exists());
        }

        // A mount claimed by another authorized step (a stale or other
        // delivery) is kept and refused; the database is never written.
        let mut stale = valid.clone();
        stale["authorization"]["step"] = json!(3);
        let stale_path = source.path().join("stale.json");
        std::fs::write(&stale_path, stale.to_string()).unwrap();
        let claimed = private_dir();
        let claimed_target = claimed.path().join("vectors.vlite");
        install(
            &stale_path,
            claimed.path(),
            &claimed_target,
            OP,
            &key_hex(7),
        )
        .unwrap();
        let held = std::fs::read(claim_path(&claimed_target).unwrap()).unwrap();
        std::fs::remove_file(&claimed_target).unwrap();
        assert_eq!(
            install(&path, claimed.path(), &claimed_target, OP, &key_hex(7))
                .unwrap_err()
                .code,
            "seed_install_conflict"
        );
        assert!(!claimed_target.exists());
        assert_eq!(
            std::fs::read(claim_path(&claimed_target).unwrap()).unwrap(),
            held
        );

        // A crash after this claim, before the database: the replay of the
        // same bundle completes the install.
        let crashed = private_dir();
        let crashed_target = crashed.path().join("vectors.vlite");
        install(&path, crashed.path(), &crashed_target, OP, &key_hex(7)).unwrap();
        std::fs::remove_file(&crashed_target).unwrap();
        std::fs::remove_file(completion_path(&crashed_target).unwrap()).unwrap();
        let resumed = install(&path, crashed.path(), &crashed_target, OP, &key_hex(7)).unwrap();
        assert_eq!(resumed.outcome, Outcome::Placed(Placement::Created));
        assert_eq!(std::fs::read(&crashed_target).unwrap(), database);
        assert!(completion_path(&crashed_target).unwrap().exists());

        // A crash after the database, before the completion: the replay
        // finds exactly the seed and records the completion.
        std::fs::remove_file(completion_path(&crashed_target).unwrap()).unwrap();
        let completed = install(&path, crashed.path(), &crashed_target, OP, &key_hex(7)).unwrap();
        assert_eq!(completed.outcome, Outcome::Placed(Placement::Matched));
        assert_eq!(completed.completion_digest, first.completion_digest);
        assert_eq!(std::fs::read(&crashed_target).unwrap(), database);
    }

    /// One installed mount: (bundle file dir, data dir, bundle path, target).
    #[cfg(target_os = "linux")]
    fn installed(bundle: &str) -> (tempfile::TempDir, tempfile::TempDir, PathBuf, PathBuf) {
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        (source, data, path, target)
    }

    /// Once completed, a replay never writes the database: a missing,
    /// different or unprivate completion, a database removed or replaced by
    /// another (other key, lineage, configuration, a link or a directory),
    /// or a database without a completion, is kept and refused.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_completed_install_admits_only_its_own_database_and_rewrites_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let bundle = fixture().to_string();
        let refused = |dir: &Path, path: &Path, target: &Path| {
            install(path, dir, target, OP, &key_hex(7))
                .unwrap_err()
                .code
        };

        // A different completion (another step's) is kept and refused.
        let (_s, data, path, target) = installed(&bundle);
        let completion = completion_path(&target).unwrap();
        let mut other: Value =
            serde_json::from_slice(&std::fs::read(&completion).unwrap()).unwrap();
        other["step"] = json!(3);
        std::fs::write(&completion, other.to_string()).unwrap();
        let before = std::fs::read(&target).unwrap();
        assert_eq!(
            refused(data.path(), &path, &target),
            "seed_install_conflict"
        );
        assert_eq!(std::fs::read(&target).unwrap(), before);
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&completion).unwrap()).unwrap(),
            other
        );

        // A completion not shown private is refused.
        let (_s, data, path, target) = installed(&bundle);
        let completion = completion_path(&target).unwrap();
        std::fs::set_permissions(&completion, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            refused(data.path(), &path, &target),
            "seed_install_conflict"
        );

        // The database removed after completion is never re-seeded.
        let (_s, data, path, target) = installed(&bundle);
        std::fs::remove_file(&target).unwrap();
        assert_eq!(
            refused(data.path(), &path, &target),
            "seed_install_conflict"
        );
        assert!(!target.exists());

        // An evolved database without a completion is refused, kept.
        let (_s, data, path, target) = installed(&bundle);
        let key = EncryptionKey::from_bytes([7; 32]);
        let mut db = Database::open_encrypted(&target, &key).unwrap();
        db.put(1, &[1.0, 2.0, 3.0], b"x").unwrap();
        drop(db);
        std::fs::remove_file(completion_path(&target).unwrap()).unwrap();
        let evolved = std::fs::read(&target).unwrap();
        assert_eq!(
            refused(data.path(), &path, &target),
            "seed_install_conflict"
        );
        assert_eq!(std::fs::read(&target).unwrap(), evolved);
        assert!(!completion_path(&target).unwrap().exists());

        // Foreign databases under this claim and completion are kept.
        let foreign = |make: &dyn Fn(&Path)| {
            let (_s, data, path, target) = installed(&bundle);
            std::fs::remove_file(&target).unwrap();
            make(&target);
            let held = std::fs::symlink_metadata(&target)
                .is_ok_and(|m| m.is_file())
                .then(|| std::fs::read(&target).unwrap());
            assert_eq!(
                refused(data.path(), &path, &target),
                "seed_install_conflict"
            );
            if let Some(held) = held {
                assert_eq!(std::fs::read(&target).unwrap(), held);
            }
        };
        let create = |target: &Path, dimensions: usize, key: u8, timestamps: bool| {
            let options = CreateOptions {
                format: Some(FormatVersion::V5),
                encryption: Some(EncryptionKey::from_bytes([key; 32])),
                commit_timestamps: timestamps,
            };
            drop(Database::create_with_options(target, dimensions, options).unwrap());
            std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        // Same key and configuration, but a new lineage.
        foreign(&|t| create(t, 3, 7, false));
        // Another key.
        foreign(&|t| create(t, 3, 8, false));
        // Other dimensions.
        foreign(&|t| create(t, 4, 7, false));
        // Commit timestamps.
        foreign(&|t| create(t, 3, 7, true));
        // Not a database.
        foreign(&|t| {
            std::fs::write(t, b"foreign").unwrap();
            std::fs::set_permissions(t, std::fs::Permissions::from_mode(0o600)).unwrap();
        });
        // A link to this very install's seed, and a directory.
        let (_keep, _seeded, _p, seeded_target) = installed(&bundle);
        foreign(&|t| std::os::unix::fs::symlink(&seeded_target, t).unwrap());
        foreign(&|t| std::fs::create_dir(t).unwrap());
        // The seed itself, hard-linked (two links) or not private.
        foreign(&|t| std::fs::hard_link(&seeded_target, t).unwrap());
        foreign(&|t| {
            std::fs::copy(&seeded_target, t).unwrap();
            std::fs::set_permissions(t, std::fs::Permissions::from_mode(0o640)).unwrap();
        });
    }

    /// A completed install's database held open by a running writer is
    /// retriable, never a conflict, and is not touched.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_completed_install_held_by_its_writer_is_retriable() {
        let (_s, data, path, target) = installed(&fixture().to_string());
        let key = EncryptionKey::from_bytes([7; 32]);
        let db = Database::open_encrypted(&target, &key).unwrap();
        let before = std::fs::read(&target).unwrap();
        assert_eq!(
            install(&path, data.path(), &target, OP, &key_hex(7))
                .unwrap_err()
                .code,
            "seed_install_failed"
        );
        drop(db);
        assert_eq!(std::fs::read(&target).unwrap(), before);
        assert_eq!(
            install(&path, data.path(), &target, OP, &key_hex(7))
                .unwrap()
                .outcome,
            Outcome::Restarted
        );
    }

    /// The generated init container reruns before every start of the
    /// writer's revision: once the legitimate writer has added data, the
    /// same bundle's replay must keep that data, not refuse or rewrite it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_restart_after_the_writer_added_data_keeps_it() {
        let bundle = fixture().to_string();
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, &bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        let key = EncryptionKey::from_bytes([7; 32]);
        let mut db = Database::open_encrypted(&target, &key).unwrap();
        db.put(1, &[1.0, 2.0, 3.0], b"tenant data").unwrap();
        drop(db);
        let evolved = std::fs::read(&target).unwrap();

        let restarted = install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        assert_eq!(restarted.outcome, Outcome::Restarted);
        assert_eq!(std::fs::read(&target).unwrap(), evolved);
        assert_eq!(Database::open_encrypted(&target, &key).unwrap().len(), 1);
    }

    /// Offline encrypted compaction of the installed, evolved database: while
    /// the maintenance source lock is held the original bundle's replay is
    /// retriable and writes nothing; once the identity-preserving candidate
    /// is installed with the maintenance job's no-clobber moves (the
    /// original saved beside it), the same replay restarts on exactly that
    /// candidate, keeping its data and the original completion, which the
    /// writer serving the file reports.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_compacted_install_is_retriable_while_compacting_and_restarts_on_its_candidate() {
        use crate::server::cloud_recovery::{move_file_no_clobber, sync_directory};
        let bundle = fixture().to_string();
        let lineage = serde_json::from_str::<Value>(&bundle).unwrap()["receipt"]["lineage"]
            .as_u64()
            .unwrap();
        let (_s, data, path, target) = installed(&bundle);
        let completion = std::fs::read(completion_path(&target).unwrap()).unwrap();
        let key = EncryptionKey::from_bytes([7; 32]);
        let payload = vec![b'x'; 4096];
        let mut db = Database::open_encrypted(&target, &key).unwrap();
        for id in 1..=64 {
            db.put(id, &[id as f32, 1.0, 2.0], &payload).unwrap();
        }
        for id in 1..64 {
            db.delete(id).unwrap();
        }
        db.close().unwrap();
        let evolved = std::fs::read(&target).unwrap();
        let replay = || install(&path, data.path(), &target, OP, &key_hex(7));

        let held = crate::maintenance::source(&target).unwrap();
        assert_eq!(replay().unwrap_err().code, "seed_install_failed");
        assert_eq!(std::fs::read(&target).unwrap(), evolved);
        drop(held);

        let work = private_dir();
        let candidate = work.path().join("candidate.vlite");
        let report = crate::maintenance::compact_identity_preserving_with_key(
            &target,
            work.path().join("staging"),
            &candidate,
            &key,
            true,
        )
        .unwrap();
        assert_eq!(report.lineage, lineage);
        assert!(
            report.bytes_reclaimed > report.source_bytes / 2,
            "{report:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), evolved);
        let compacted = std::fs::read(&candidate).unwrap();
        let original = data
            .path()
            .join(format!("vectors.vlite.pre-maintenance-{OP}"));
        move_file_no_clobber(&target, &original).unwrap();
        move_file_no_clobber(&candidate, &target).unwrap();
        sync_directory(data.path()).unwrap();

        let restarted = replay().unwrap();
        assert_eq!(restarted.outcome, Outcome::Restarted);
        assert_eq!(restarted.completion_digest, sha256_hex(&completion));
        assert_eq!(std::fs::read(&path).unwrap(), bundle.as_bytes());
        assert_eq!(std::fs::read(&target).unwrap(), compacted);
        assert_eq!(std::fs::read(&original).unwrap(), evolved);
        assert_eq!(
            std::fs::read(completion_path(&target).unwrap()).unwrap(),
            completion
        );
        let served = Database::open_encrypted(&target, &key).unwrap();
        assert_eq!(served.lineage(), Some(lineage));
        assert_eq!(served.len(), 1);
        assert_eq!(served.get(64).unwrap().unwrap().payload, payload);
        assert!(served.get(1).unwrap().is_none());
        assert_eq!(
            served_install_report(&target, &served),
            Some(json!({
                "completion_base64": BASE64_STANDARD.encode(&completion),
                "database_lineage": lineage,
            }))
        );
    }

    /// A replay racing a maintenance run's moves waits on the install
    /// interlock the run holds across them: in the gap (the original saved
    /// aside, nothing installed yet) the replay is retriable, never a
    /// conflict, and creates nothing; once the run installs its file and
    /// releases, the waiting replay restarts on it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_replay_waits_out_a_maintenance_move_and_never_conflicts_or_creates() {
        use crate::server::cloud_recovery::move_file_no_clobber;
        let (_s, data, path, target) = installed(&fixture().to_string());
        let replay = || install(&path, data.path(), &target, OP, &key_hex(7));
        let names = |dir: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let original = data
            .path()
            .join(format!("vectors.vlite.pre-maintenance-{OP}"));
        let held = maintenance_interlock(&target).unwrap().unwrap();
        move_file_no_clobber(&target, &original).unwrap();
        let gap = names(data.path());
        assert_eq!(replay().unwrap_err().code, "seed_install_failed");
        assert_eq!(names(data.path()), gap, "nothing is created in the gap");

        let (from, to) = (original.clone(), target.clone());
        let finish = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            move_file_no_clobber(&from, &to).unwrap();
            drop(held);
        });
        assert_eq!(replay().unwrap().outcome, Outcome::Restarted);
        finish.join().unwrap();
        assert!(!original.exists());
    }

    /// The live report binds to the file the server actually opened: only
    /// the installer's pinned target itself reports its completion. Another
    /// encrypted database with the same key and lineage (a copy, a reader's
    /// file), an in-memory database, or a pinned entry that is a link to the
    /// opened file, never borrows that completion.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_opened_pinned_database_reports_its_completion() {
        use std::os::unix::fs::PermissionsExt;
        let (_s, data, _path, target) = installed(&fixture().to_string());
        let key = EncryptionKey::from_bytes([7; 32]);
        let installed = std::fs::read(completion_path(&target).unwrap()).unwrap();

        let other = private_dir();
        let copy = other.path().join("vectors.vlite");
        std::fs::copy(&target, &copy).unwrap();
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o600)).unwrap();
        let copied = Database::open_encrypted(&copy, &key).unwrap();
        let served = Database::open_encrypted(&target, &key).unwrap();
        assert_eq!(copied.lineage(), served.lineage());
        assert!(copied.is_encrypted());
        assert_eq!(served_install_report(&target, &copied), None);

        let report = served_install_report(&target, &served).unwrap();
        assert_eq!(
            report["completion_base64"],
            json!(BASE64_STANDARD.encode(&installed))
        );

        let memory = Database::create_in_memory(3, CreateOptions::default()).unwrap();
        assert_eq!(served_install_report(&target, &memory), None);

        // A pinned entry that only links to the opened file is not it.
        let linked = private_dir();
        let link = linked.path().join("vectors.vlite");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let beside = completion_path(&link).unwrap();
        std::fs::write(&beside, &installed).unwrap();
        std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(seed_install_report(&link, served.lineage(), true).is_some());
        assert_eq!(served_install_report(&link, &served), None);

        // Nor does an entry that replaced the opened file after it opened.
        let moved = data.path().join("moved.vlite");
        std::fs::rename(&target, &moved).unwrap();
        std::fs::copy(&moved, &target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(seed_install_report(&target, served.lineage(), true).is_some());
        assert_eq!(served_install_report(&target, &served), None);
        drop(data);
    }
}
