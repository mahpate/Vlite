//! Explicit writer enrollment and the serving process's periodic authority check.

use std::{ffi::OsString, path::Path, path::PathBuf, time::Duration};

use serde_json::{Value, json};
use tokio::sync::watch;

use super::{
    ApiError, Service,
    authority::{
        AuthorityError, AuthorityStore, HeadRef, Maintenance, Observed, Phase, Planned, Record,
        WriterProfile,
    },
    cloud_backup::{MAX_DATABASE_BYTES, PinKind, Sets},
    cloud_recovery::{Staging, rename_no_replace, sync_directory},
    gateway_mode::{flags, utf8},
    tenant_provisioning::guard::Guards,
    writer_fence::{State, WriterFence},
};

pub(in crate::server) mod barrier;
/// DD-009 S7 bootstrap: the one trusted prepare-transfer CAS, shared by the
/// S2d control and `authority prepare-transfer`; never in a release build.
#[cfg(any(test, feature = "ha-fault-barriers"))]
mod bootstrap;
/// DD-009 S2c: the disposable writer's startup.
mod disposable;
pub(in crate::server) use disposable::ClaimedAttempt;
/// ITEM-010, DD-009 decision 23(c): one run of the writer a managed Create
/// transferred to, over its own stores (test builds on Linux only).
#[cfg(all(test, target_os = "linux"))]
pub(in crate::server) use disposable::tests::exercise_transferred_writer;
/// DD-009 S2: the disposable writer image (`--writer-profile disposable-v1`).
pub(in crate::server) mod image;
/// Offline maintenance job: `vlite-server maintenance`.
mod maintenance_job;
mod planned;
pub use maintenance_job::maintenance_command;
pub(in crate::server) use maintenance_job::measure_image::{
    CapacityTrial, measure_encrypted_image,
};
/// DD-009 decision 22(d): a REST request's fault-barrier site.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) mod request_site;
mod seed_publication;

/// DD-009 S7 bootstrap: `prepare-transfer` and its flags exist only in test
/// and fault-barrier builds, so a release build's usage never names them.
#[cfg(any(test, feature = "ha-fault-barriers"))]
macro_rules! bootstrap_usage {
    (verb) => {
        "|prepare-transfer"
    };
    (flags) => {
        " [prepare-transfer only (test and fault-barrier builds), all required: --expected-epoch <n> --expected-revision <32 lowercase hex> --expected-etag <etag>] [prepare-transfer only, optional: --authority-binding <32 lowercase hex>]"
    };
}
#[cfg(not(any(test, feature = "ha-fault-barriers")))]
macro_rules! bootstrap_usage {
    ($part:ident) => {
        ""
    };
}

const AUTHORITY_USAGE: &str = concat!(
    "vlite-server authority init|show|seed-publish",
    bootstrap_usage!(verb),
    " --target-file <json> [--shared-key-file <path>] [init only, all required: --installation-id <id> --scope-id <id> --lineage <16 lowercase hex>] [init only: --writer-profile legacy|disposable-v1] [init only: --authority-binding <32 lowercase hex>] [seed-publish only, all required: --installation-id <id> --scope-id <id> --archive-policy-file <json> --staging-dir <dir> --seed-id <32 lowercase hex> --dimensions <n>] [seed-publish only, optional pair: --tenant-id <32 lowercase hex> --approve-no-readers absent-v1]",
    bootstrap_usage!(flags),
);

#[cfg(not(any(test, feature = "ha-fault-barriers")))]
const AUTHORITY_VERBS: &str = "the verb must be init, show or seed-publish";
#[cfg(any(test, feature = "ha-fault-barriers"))]
const AUTHORITY_VERBS: &str = "the verb must be init, show, seed-publish or prepare-transfer";

fn describe(error: AuthorityError) -> String {
    let error = ApiError::from(error);
    format!("{}: {}", error.code, error.message)
}

fn summary(record: &Record) -> Value {
    let mut summary = json!({
        "schema": record.schema,
        "installation_id": record.installation_id,
        "scope_id": record.scope_id,
        "lineage": record.lineage,
        "epoch": record.epoch,
        "revision": record.revision,
        "phase": record.phase,
        "writer_present": record.writer_id.is_some(),
        "base": record.base,
        "head": record.head,
    });
    // CR-S5-S2b: only a marked record names its profile, so legacy output
    // is unchanged.
    if let Some(profile) = record.writer_profile {
        summary["writer_profile"] = json!(profile);
    }
    // Only a bound record names its (nonsecret) binding.
    if let Some(binding) = &record.binding {
        summary["binding"] = json!(binding);
    }
    if let Some(plan) = &record.planned {
        // The cut also contains a writer ID. Keep it out of operator output.
        summary["planned"] = match plan.as_ref() {
            Planned::Requested { operation_id } => {
                json!({"state": "requested", "operation_id": operation_id})
            }
            Planned::Sealed { cut, .. } => json!({
                "state": "sealed",
                "cut": {"operation_id": cut.operation_id, "head": cut.head, "bytes": cut.bytes}
            }),
        };
    }
    summary
}

/// CR-S5-S2a: a writer claims only a target created for its own profile
/// (`None`: legacy, the absent marker), checked before its claim.
fn check_profile(record: &Record, profile: Option<WriterProfile>) -> Result<(), String> {
    if record.writer_profile == profile {
        // S7a finding 1 (coordinator ruling): a disposable writer's archive
        // runtime seeds the record's installation ID, so an ID that runtime
        // refuses is refused here first, before the claim, with its code and
        // text. A legacy writer keeps the general ID rule.
        if profile == Some(WriterProfile::DisposableV1)
            && !super::backup_policy::valid_installation(&record.installation_id)
        {
            return Err(base_refusal(
                "archive_policy_invalid",
                super::backup_policy::INVALID_INSTALLATION,
            ));
        }
        return Ok(());
    }
    let name = |profile: Option<WriterProfile>| match profile {
        None => "legacy",
        Some(WriterProfile::DisposableV1) => "disposable-v1",
    };
    Err(base_refusal(
        "writer_profile_mismatch",
        format!(
            "the writer authority was created for a {} writer and this writer is {}",
            name(record.writer_profile),
            name(profile)
        ),
    ))
}

/// The opt-in template binding: a writer prepares and claims a record only
/// when its `--authority-binding` equals the record's exactly (both absent
/// included), checked before any database effect. Neither value is echoed.
fn check_binding(record: &Record, binding: Option<&str>) -> Result<(), String> {
    let message = match (record.binding.as_deref(), binding) {
        (recorded, presented) if recorded == presented => return Ok(()),
        (Some(_), None) => {
            "the writer authority is bound to a template and this writer has no --authority-binding"
        }
        (None, Some(_)) => {
            "the writer authority is unbound and this writer has an --authority-binding"
        }
        _ => {
            "the writer authority is bound to another template than this writer's --authority-binding"
        }
    };
    Err(base_refusal("writer_authority_binding_mismatch", message))
}

/// Blocking operator command; call off the async runtime.
pub fn authority_command(args: &[OsString]) -> Result<Value, String> {
    authority_command_with(args, WriterAuthority::connect)
}

/// An `--authority-binding` value: 32 lowercase hex, never echoed.
fn binding_argument(value: OsString, usage: impl Fn(&str) -> String) -> Result<String, String> {
    value
        .into_string()
        .ok()
        .filter(|binding| super::authority::valid_binding(binding))
        .ok_or_else(|| usage("--authority-binding must be 32 lowercase hexadecimal characters"))
}

/// [`authority_command`] with the target connection injected, so tests can
/// use fake stores. `connect` runs only after every argument is valid.
fn authority_command_with(
    args: &[OsString],
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
) -> Result<Value, String> {
    let verb = match args.first().and_then(|arg| arg.to_str()) {
        Some("init") => "init",
        Some("show") => "show",
        Some("seed-publish") => "seed-publish",
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        Some("prepare-transfer") => "prepare-transfer",
        _ => "invalid",
    };
    let result = (|| {
        let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {AUTHORITY_USAGE}");
        if verb == "invalid" {
            return Err(usage(AUTHORITY_VERBS));
        }
        let mut allowed = vec!["--target-file", "--shared-key-file"];
        match verb {
            "init" => allowed.extend([
                "--installation-id",
                "--scope-id",
                "--lineage",
                "--writer-profile",
                "--authority-binding",
            ]),
            "seed-publish" => allowed.extend([
                "--installation-id",
                "--scope-id",
                "--archive-policy-file",
                "--staging-dir",
                "--seed-id",
                "--dimensions",
                "--tenant-id",
                "--approve-no-readers",
            ]),
            #[cfg(any(test, feature = "ha-fault-barriers"))]
            "prepare-transfer" => allowed.extend(bootstrap::FLAGS),
            _ => {}
        }
        let mut values = flags(&args[1..], &allowed, AUTHORITY_USAGE)?;
        if verb == "seed-publish" {
            return seed_publication::command(values, connect);
        }
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        if verb == "prepare-transfer" {
            return bootstrap::command(values, connect);
        }
        let profile = match values.remove("--writer-profile") {
            None => None,
            Some(value) => match value.to_str() {
                Some("legacy") => None,
                Some("disposable-v1") => Some(WriterProfile::DisposableV1),
                _ => return Err(usage("--writer-profile must be legacy or disposable-v1")),
            },
        };
        let binding = match values.remove("--authority-binding") {
            None => None,
            Some(value) => Some(binding_argument(value, usage)?),
        };
        if binding.is_some() && profile == Some(WriterProfile::DisposableV1) {
            return Err(usage(
                "--authority-binding is not supported with --writer-profile disposable-v1",
            ));
        }
        let mut required = |name: &str| {
            values
                .remove(name)
                .ok_or_else(|| usage(&format!("{name} is required")))
        };
        let target = PathBuf::from(required("--target-file")?);
        let init = if verb == "init" {
            Some((
                utf8("--installation-id", required("--installation-id")?)?,
                utf8("--scope-id", required("--scope-id")?)?,
                utf8("--lineage", required("--lineage")?)?,
            ))
        } else {
            None
        };
        // S7a finding 1 (coordinator ruling): a disposable-v1 target's
        // installation ID must be one its writers' archive runtime can seed.
        if profile == Some(WriterProfile::DisposableV1)
            && init.as_ref().is_some_and(|(installation, _, _)| {
                !super::backup_policy::valid_installation(installation)
            })
        {
            return Err(usage(super::backup_policy::INVALID_INSTALLATION));
        }
        let key = values.remove("--shared-key-file").map(PathBuf::from);
        let store = connect(&target, key.as_deref())?.store;
        let observed = match init {
            Some((installation, scope, lineage)) => {
                store.create_bound(&installation, &scope, &lineage, profile, binding.as_deref())
            }
            None => store.read(),
        }
        .map_err(describe)?;
        // DD-009 S7 bootstrap: the ETag as observed, so one `show` gives
        // `prepare-transfer` its whole expectation.
        let mut printed = summary(&observed.record);
        printed["etag"] = json!(observed.etag);
        Ok(printed)
    })();
    let outcome = match &result {
        Ok(_) => "ok",
        Err(error) => error.split(':').next().unwrap_or("internal_error"),
    };
    super::log_stderr(
        if result.is_ok() { "info" } else { "warn" },
        "authority",
        json!({"event": "authority_command", "verb": verb, "outcome": outcome}).to_string(),
    );
    result
}

/// Unclaimed authority connection used only by the server binary.
#[doc(hidden)]
pub struct WriterAuthority {
    store: AuthorityStore,
    target: super::cloud_backup::Target,
    sets: Sets,
    prepared: Option<Prepared>,
    /// The validated `--archive-policy-file`, for CR-S3-1's profile binding.
    policy: Option<super::backup_policy::Policy>,
    /// DD-009 S2c: a disposable writer's restored attempt.
    image: Option<disposable::PreparedImage>,
    /// Decision 27: whether this start configures a memory-bindings file.
    memory_bindings: bool,
    /// DD-009 slice C: the `--writer-image-capacity-file` a disposable start
    /// loads at its precheck.
    capacity_file: Option<PathBuf>,
    /// The database key: an encrypted HA writer restores, replays and
    /// inspects its archived base with it.
    encryption_key: Option<crate::EncryptionKey>,
    /// `--authority-binding`: the template binding this writer presents.
    binding: Option<String>,
}

struct Prepared {
    observed: Observed,
    restored: Option<(u64, u64)>,
    /// The `Ready` maintenance handoff this start verified at the database
    /// path instead of restoring the base; its claim consumes it.
    maintenance: Option<String>,
}

fn base_refusal(code: &'static str, message: impl Into<String>) -> String {
    let error = ApiError::new(axum::http::StatusCode::CONFLICT, code, message);
    format!("{}: {}", error.code, error.message)
}

fn mismatch(message: impl Into<String>) -> String {
    base_refusal("writer_authority_base_mismatch", message)
}

fn restore_error(error: ApiError) -> String {
    match error.code {
        "cloud_set_corrupt"
        | "cloud_set_not_found"
        | "cloud_set_unpublished"
        | "writer_authority_invalid"
        | "pitr_archive_missing" => mismatch(error.message),
        _ => format!("{}: {}", error.code, error.message),
    }
}

/// Decision 22c: the HTTP status of each typed refusal a writer authority
/// startup ends with (each as its own constructor assigns it); `None` for
/// any other error text.
fn refusal_status(code: &str) -> Option<axum::http::StatusCode> {
    use axum::http::StatusCode;
    Some(match code {
        "invalid_arguments" | "invalid_target" | "invalid_shared_key" => StatusCode::BAD_REQUEST,
        "writer_authority_exists"
        | "writer_authority_conflict"
        | "writer_authority_claimed"
        | "writer_authority_lineage_mismatch"
        | "writer_authority_base_unverified"
        | "writer_authority_base_mismatch"
        | "writer_authority_target_mismatch"
        | "writer_fenced"
        | "writer_profile_mismatch"
        | "writer_authority_binding_mismatch"
        | "writer_memory_bindings_unsupported"
        | "writer_image_root_unverified"
        | "writer_image_capacity_invalid"
        | "writer_image_base_missing"
        | "writer_image_attempt_exists"
        | "writer_image_membership_sealed"
        | "writer_archive_state_not_fresh"
        | "writer_maintenance_in_progress"
        | "writer_maintenance_mismatch"
        | "lifecycle_reserved"
        | "lifecycle_write_disabled"
        | "cloud_set_unavailable"
        | "cloud_pins_full"
        | "reader_capacity_exceeded" => StatusCode::CONFLICT,
        "writer_image_space_insufficient" | "restore_insufficient_space" => {
            StatusCode::INSUFFICIENT_STORAGE
        }
        "writer_authority_missing"
        | "writer_authority_unavailable"
        | "writer_authority_unresolved"
        | "writer_attempt_work_unavailable"
        | "lifecycle_guard_unavailable"
        | "lifecycle_guard_invalid" => StatusCode::SERVICE_UNAVAILABLE,
        "writer_authority_invalid" | "cloud_store_failed" => StatusCode::BAD_GATEWAY,
        "internal_error" | "ha_control_failed" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => return None,
    })
}

impl WriterAuthority {
    /// Decision 22c: the JSON line a writer authority startup prints when it
    /// fails: the error text, and for a typed refusal its `code` and HTTP
    /// `status`. Nothing was served: no listener binds before the claim.
    #[doc(hidden)]
    pub fn refusal_line(error: &str) -> Value {
        let mut line = json!({ "error": error });
        if let Some((code, _)) = error.split_once(": ")
            && let Some(status) = refusal_status(code)
        {
            line["code"] = json!(code);
            line["status"] = json!(status.as_u16());
        }
        line
    }

    /// Reads and checks the writer archive policy against this authority's
    /// target, and keeps it for the profile binding (CR-S3-1).
    #[doc(hidden)]
    pub fn validate_archive_policy(&mut self, path: &Path) -> Result<(), String> {
        let policy = super::backup_policy::read_writer_policy(path).map_err(|e| e.to_string())?;
        super::backup_policy::check_writer_target(&policy.target, &self.target)
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        self.policy = Some(policy);
        Ok(())
    }

    /// Decision 27: records whether this start configures a memory-bindings
    /// file (`--memory-bindings-file` or `VLITE_MEMORY_BINDINGS_FILE`). A
    /// disposable-v1 writer refuses one before its root, its authority read
    /// or any attempt; a legacy writer is unaffected.
    #[doc(hidden)]
    pub fn set_memory_bindings(&mut self, configured: bool) {
        self.memory_bindings = configured;
    }

    /// DD-009 slice C (decision 24(d)): the `--writer-image-capacity-file` a
    /// disposable-v1 start loads at its precheck, before its root. A legacy
    /// writer never reads it; the binary refuses the flag without
    /// disposable-v1.
    #[doc(hidden)]
    pub fn set_encryption_key(&mut self, key: Option<crate::EncryptionKey>) {
        self.encryption_key = key;
    }

    #[doc(hidden)]
    pub fn set_capacity_file(&mut self, path: Option<PathBuf>) {
        self.capacity_file = path;
    }

    /// `--authority-binding`: the template binding (32 lowercase hex, checked
    /// by the binary) this writer presents. Startup requires the record's
    /// binding to equal it exactly, both absent included, before any
    /// database restore, move or pin, and claims only on that equality. A
    /// disposable start refuses one.
    #[doc(hidden)]
    pub fn set_binding(&mut self, binding: Option<String>) {
        self.binding = binding;
    }

    #[doc(hidden)]
    pub fn connect(target: &Path, key: Option<&Path>) -> Result<Self, String> {
        let invalid =
            || "invalid_target: the authority target could not be read consistently".to_owned();
        let bytes = super::backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .ok_or_else(invalid)?;
        let sets = super::cloud_recovery::connect_explicit(target, key)
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        if super::backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .as_ref()
            != Some(&bytes)
        {
            return Err(invalid());
        }
        let target = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let (store, prefix) = sets.coordination();
        Ok(Self {
            store: AuthorityStore::new(store, prefix),
            target,
            sets,
            prepared: None,
            policy: None,
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: None,
            encryption_key: None,
        })
    }

    /// Rejects configurations for which the persistent restore is unsafe. An
    /// encrypted database restores with its key ([`Self::set_encryption_key`]),
    /// and its archive must then carry the encrypted HA profile.
    #[doc(hidden)]
    pub fn check_database_configuration(
        persistent: bool,
        selected: bool,
        recovery: bool,
    ) -> Result<(), String> {
        if !persistent || selected || recovery {
            return Err(base_refusal(
                "writer_authority_base_unverified",
                "archive recovery requires a persistent database without a managed selection or recovery mode",
            ));
        }
        Ok(())
    }

    /// Blocking startup recovery, before opening the database or claiming authority.
    #[doc(hidden)]
    pub fn prepare_database(&mut self, database: &Path) -> Result<Option<Value>, String> {
        if self.prepared.is_some() || self.image.is_some() {
            return Err(base_refusal(
                "writer_authority_conflict",
                "writer startup was already prepared; it cannot be retried",
            ));
        }
        // CR-S3-1: a legacy start binds no enrollment, so a policy that
        // carries a disposable budget is refused before the authority read.
        super::writer_fence::admission::bind(None, self.policy.as_ref())?;
        let observed = self.store.read().map_err(|error| match error {
            AuthorityError::Invalid => mismatch("the archived base authority record is invalid"),
            error => describe(error),
        })?;
        check_profile(&observed.record, None)?;
        check_binding(&observed.record, self.binding.as_deref())?;
        self.prepared = Some(Prepared {
            observed: observed.clone(),
            restored: None,
            maintenance: None,
        });
        let record = &observed.record;
        if let Some(maintenance) = &record.maintenance {
            return self.prepare_maintenance(database, record, maintenance);
        }
        let Some(base) = record.base.as_ref().filter(|_| record.writer_id.is_none()) else {
            // Nothing is restored, so the claim needs the authority's own
            // lineage at `database`. A missing file can only be opened by
            // `--create-if-missing`, which mints a fresh lineage the claim
            // refuses, so refuse first and never create it: a later seed
            // install (or operator restore) finds the target still absent.
            return match std::fs::symlink_metadata(database) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(
                    "writer_authority_lineage_mismatch: no database exists at the configured path; \
                     startup never creates a database for an existing authority"
                        .into(),
                ),
                _ => Ok(None),
            };
        };
        if record.phase != Phase::Recovering || base.epoch >= record.epoch {
            return Err(mismatch("the base must precede the recovering epoch"));
        }
        let parent = database
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut name = database.as_os_str().to_os_string();
        name.push(format!(".superseded-epoch{}", base.epoch));
        let superseded = PathBuf::from(name);
        let io_error = |error: std::io::Error| {
            format!("writer_authority_unavailable: cannot install the archived base: {error}")
        };
        let exists = |path: &Path| match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(true),
            Ok(_) => Err(base_refusal(
                "writer_authority_base_unverified",
                "the restore destination must be a regular file",
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(io_error(error)),
        };
        if exists(&superseded)? {
            return Err(base_refusal(
                "writer_authority_base_unverified",
                "the superseded database already exists; preserve or remove it before restarting",
            ));
        }
        let had_database = exists(database)?;
        let staging = Staging::create(parent).map_err(io_error)?;
        let download = staging.path().join("download");
        super::cloud_backup::create_private_subdir(&download).map_err(io_error)?;
        let (staged, lineage) = restore_base(
            &self.sets,
            record,
            base,
            &download,
            "writer startup base restore",
            MAX_DATABASE_BYTES,
            self.encryption_key.as_ref(),
        )?;
        // The engine has no WAL or lock sidecar. Drop the disposable ANN cache
        // so no cache from the superseded database can be loaded after restore.
        match std::fs::remove_file(crate::Database::ann_snapshot_path(database)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
        if had_database {
            rename_no_replace(database, &superseded).map_err(io_error)?;
        }
        if let Err(error) = rename_no_replace(&staged, database) {
            if had_database {
                rename_no_replace(&superseded, database).map_err(|rollback| format!(
                    "writer_authority_unavailable: base installation failed ({error}); rollback failed ({rollback}); the original database is at {}",
                    superseded.display()
                ))?;
            }
            return Err(io_error(error));
        }
        sync_directory(parent).map_err(io_error)?;
        self.prepared
            .as_mut()
            .expect("prepared observation")
            .restored = Some((base.sequence, lineage));
        Ok(Some(json!({
            "set_id": base.set_id, "epoch": base.epoch, "sequence": base.sequence,
            "lineage": record.lineage,
            "superseded": had_database.then(|| superseded.display().to_string()),
        })))
    }

    /// Offline maintenance: a `Frozen` handoff refuses (the job owns the
    /// file); a `Ready` one is started from the file the job installed at
    /// `database`, never from the archived base, once its digest, sequence
    /// and lineage match the handoff.
    fn prepare_maintenance(
        &mut self,
        database: &Path,
        record: &Record,
        maintenance: &Maintenance,
    ) -> Result<Option<Value>, String> {
        let refuse = |message: &str| base_refusal("writer_maintenance_mismatch", message);
        let (Some(sequence), Some(sha256), Some(outcome)) = (
            maintenance.sequence,
            maintenance.database_sha256.as_deref(),
            maintenance.outcome,
        ) else {
            return Err(base_refusal(
                "writer_maintenance_in_progress",
                format!(
                    "offline maintenance {} holds the writer; wait for it to finish or recover it",
                    maintenance.operation_id
                ),
            ));
        };
        match std::fs::symlink_metadata(database) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err(refuse("the maintained database must be a regular file")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(refuse("no database exists at the configured path"));
            }
            Err(error) => {
                return Err(format!(
                    "writer_authority_unavailable: cannot read the maintained database: {error}"
                ));
            }
        }
        let (digest, _) = super::cloud_backup::hash_file(database).map_err(|error| {
            format!("writer_authority_unavailable: cannot hash the maintained database: {error}")
        })?;
        if digest != sha256 {
            return Err(refuse(
                "the database at the configured path is not the one maintenance installed",
            ));
        }
        let detail = inspect_detail(database, self.encryption_key.as_ref()).map_err(|error| {
            refuse(&format!(
                "the maintained database failed inspection: {error}"
            ))
        })?;
        let lineage = detail
            .lineage
            .filter(|lineage| format!("{lineage:016x}") == record.lineage)
            .ok_or_else(|| refuse("the maintained database lineage differs from the authority"))?;
        if detail.inspection.commits != sequence {
            return Err(refuse(
                "the maintained database sequence differs from the handoff",
            ));
        }
        // The ANN snapshot is a disposable cache of the pre-maintenance file.
        match std::fs::remove_file(crate::Database::ann_snapshot_path(database)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "writer_authority_unavailable: cannot drop the ANN cache: {error}"
                ));
            }
        }
        let prepared = self.prepared.as_mut().expect("prepared observation");
        prepared.restored = Some((sequence, lineage));
        prepared.maintenance = Some(maintenance.operation_id.clone());
        Ok(Some(json!({
            "maintenance": maintenance.operation_id, "outcome": outcome,
            "sequence": sequence, "lineage": record.lineage,
        })))
    }
}

/// Pins `base`, downloads at most `capacity` bytes of it into the empty
/// private `download` directory, and verifies it against `record`: set,
/// manifest, HA scope, epoch, lineage, the replayed head and the restored
/// sequence. Each archived checkpoint replayed reaches DD-009's
/// `during-restore-replay` at the thread's archive barrier site, which only
/// a disposable writer's restore enters. The pin is always released; the
/// verified file stays in `download`. Returns its path and lineage.
fn restore_base(
    sets: &Sets,
    record: &Record,
    base: &HeadRef,
    download: &Path,
    pin_reason: &str,
    capacity: u64,
    key: Option<&crate::EncryptionKey>,
) -> Result<(PathBuf, u64), String> {
    restore_pinned(sets, record, base, pin_reason, key, |pin| {
        let fetched = sets
            .fetch_with_key(&base.set_id, pin, download, capacity, key)
            .map_err(restore_error)?;
        check_fetched(&fetched, record, base)?;
        sets.restore_ha_head_with_key(&fetched, download, base, key)
            .map_err(restore_error)?;
        Ok(fetched)
    })
}

/// [`crate::maintenance::inspect_detail`], authenticated with `key` for an
/// encrypted database.
fn inspect_detail(
    path: &Path,
    key: Option<&crate::EncryptionKey>,
) -> crate::Result<crate::maintenance::InspectionDetail> {
    match key {
        Some(key) => crate::maintenance::inspect_detail_with_key(path, key),
        None => crate::maintenance::inspect_detail(path),
    }
}

/// DD-009 slice C (CR-S3-7): [`restore_base`] for a disposable attempt,
/// through C's restore permit. The permit's download and replay run with
/// their strict space checks (B2's `Sets::restore_permitted`, the only
/// disposable download and replay entrypoint), then the same verification.
fn restore_permitted(
    sets: &Sets,
    record: &Record,
    base: &HeadRef,
    permit: super::cloud_backup::work::RestorePermit,
    pin_reason: &str,
    key: Option<&crate::EncryptionKey>,
) -> Result<(PathBuf, u64), String> {
    restore_pinned(sets, record, base, pin_reason, key, |pin| {
        let (fetched, _) = sets
            .restore_permitted(permit, pin, key)
            .map_err(restore_error)?;
        check_fetched(&fetched, record, base)?;
        Ok(fetched)
    })
}

/// The fetched base is the authority's: its HA scope, set, manifest, lineage
/// and epoch.
fn check_fetched(
    fetched: &super::cloud_backup::Fetched,
    record: &Record,
    base: &HeadRef,
) -> Result<(), String> {
    let identity = fetched
        .ha
        .as_ref()
        .ok_or_else(|| mismatch("the base has no HA manifest"))?;
    identity
        .check_scope(&fetched.manifest.installation_id, record)
        .map_err(restore_error)?;
    if fetched.record.set_id != base.set_id
        || fetched.record.manifest_sha256 != base.manifest_sha256
        || fetched.manifest.source_lineage.as_deref() != Some(record.lineage.as_str())
        || identity.epoch != base.epoch
    {
        return Err(mismatch(
            "the base set, manifest, epoch or lineage differs from the authority",
        ));
    }
    Ok(())
}

/// One operation pin on `base` around `fetch` (given the pin's id), then the
/// restored database's inspection (sequence and lineage) and sync. The pin
/// is always released.
fn restore_pinned(
    sets: &Sets,
    record: &Record,
    base: &HeadRef,
    pin_reason: &str,
    key: Option<&crate::EncryptionKey>,
    fetch: impl FnOnce(&str) -> Result<super::cloud_backup::Fetched, String>,
) -> Result<(PathBuf, u64), String> {
    let io_error = |error: std::io::Error| {
        image::note_local_write(&error);
        format!("writer_authority_unavailable: cannot install the archived base: {error}")
    };
    let pin = sets
        .pin(
            &base.set_id,
            pin_reason,
            PinKind::Operation,
            super::admin::now_ms() as u64,
        )
        .map_err(restore_error)?;
    let verified = (|| {
        let fetched = fetch(&pin.id)?;
        let detail = inspect_detail(&fetched.database, key).map_err(|error| {
            mismatch(format!("the restored database failed inspection: {error}"))
        })?;
        if detail.inspection.commits != base.sequence
            || detail
                .lineage
                .map(|lineage| format!("{lineage:016x}"))
                .as_deref()
                != Some(record.lineage.as_str())
        {
            return Err(mismatch(
                "the restored sequence or lineage differs from the base",
            ));
        }
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fetched.database)
            .and_then(|file| file.sync_all())
            .map_err(io_error)?;
        Ok((fetched.database, detail.lineage.expect("verified lineage")))
    })();
    let released = sets.release(&base.set_id, &pin.id, super::admin::now_ms() as u64);
    match (verified, released) {
        (Ok(verified), Ok(())) => Ok(verified),
        (Err(error), Ok(())) => Err(error),
        (result, Err(error)) => Err(format!(
            "{}; operation pin {} on set {} could not be released: {}",
            result
                .err()
                .unwrap_or_else(|| "writer_authority_unavailable: restore cleanup failed".into()),
            pin.id,
            base.set_id,
            error.message
        )),
    }
}

#[cfg(test)]
pub(super) fn claim(store: AuthorityStore, lineage: Option<u64>) -> Result<WriterFence, String> {
    claim_prepared(store, lineage, None, None, None)
}

fn claim_prepared(
    store: AuthorityStore,
    lineage: Option<u64>,
    sequence: Option<u64>,
    prepared: Option<Prepared>,
    binding: Option<&str>,
) -> Result<WriterFence, String> {
    let (observed, restored, maintenance) = match prepared {
        Some(prepared) => (prepared.observed, prepared.restored, prepared.maintenance),
        None => (store.read().map_err(describe)?, None, None),
    };
    check_profile(&observed.record, None)?;
    check_binding(&observed.record, binding)?;
    if lineage.map(|lineage| format!("{lineage:016x}")).as_deref()
        != Some(observed.record.lineage.as_str())
    {
        if restored.is_some() {
            return Err(mismatch(
                "the opened database lineage differs from the restored base",
            ));
        }
        return Err(
            "writer_authority_lineage_mismatch: authority and database must have the same v4 lineage"
                .into(),
        );
    }
    if observed.record.writer_id.is_some() {
        return Err(
            "writer_authority_claimed: explicit failover is required before another writer starts"
                .into(),
        );
    }
    if let Some(base) = &observed.record.base {
        // A maintenance start verified the installed file at the handoff's
        // sequence, which may follow the base; anything else, the base's.
        let expected = match (&observed.record.maintenance, &maintenance) {
            (None, None) => base.sequence,
            (Some(handoff), Some(id)) if handoff.operation_id == *id => {
                handoff.sequence.unwrap_or(u64::MAX)
            }
            _ => {
                return Err(base_refusal(
                    "writer_maintenance_mismatch",
                    "startup did not verify the maintenance handoff it would claim",
                ));
            }
        };
        match restored {
            None => {
                return Err(base_refusal(
                    "writer_authority_base_unverified",
                    "startup has not restored the archived base",
                ));
            }
            Some((restored_sequence, restored_lineage))
                if sequence == Some(expected)
                    && sequence == Some(restored_sequence)
                    && lineage == Some(restored_lineage) => {}
            Some(_) => {
                return Err(mismatch(
                    "the opened database differs from the restored base",
                ));
            }
        }
    } else if observed.record.maintenance.is_some() || maintenance.is_some() {
        return Err(base_refusal(
            "writer_maintenance_mismatch",
            "a maintenance handoff requires an archived base",
        ));
    }
    // design-tenant-provisioning ITEM-007: a target a managed lifecycle
    // operation holds stays unwritable until that operation enables writes.
    // Checked at the claim only: a writer already serving is not stopped.
    Guards::of(&store)
        .check_write_enable()
        .map_err(|refusal| format!("{}: {}", refusal.code(), refusal.message()))?;
    let (claim, _) = match &maintenance {
        Some(id) => {
            store.claim_maintenance_bound(&observed, id, binding, super::admin::now_ms() as u64)
        }
        None => store.claim_bound(&observed, binding, super::admin::now_ms() as u64),
    }
    .map_err(describe)?;
    let epoch = claim.epoch;
    let writer_prefix = claim.writer_id[..8].to_owned();
    let fence = WriterFence::new(store, claim);
    if maintenance.is_some() {
        fence.require_fresh_base();
        if observed.record.sealed_cut().is_some() {
            fence.hold_planned();
        }
    }
    for state in [State::Claiming, State::Recovering, State::Serving] {
        fence
            .transition(state)
            .map_err(|_| "internal_error: invalid writer startup transition".to_owned())?;
    }
    super::log_stderr(
        "info",
        "authority",
        json!({"event":"writer_authority_claimed", "epoch":epoch, "writer_id_prefix":writer_prefix})
            .to_string(),
    );
    Ok(fence)
}

impl Service {
    #[doc(hidden)]
    pub async fn initialize_archive_base(&self) {
        let ops = self.ops.clone();
        if tokio::task::spawn_blocking(move || ops.initial_archive_base())
            .await
            .is_err()
        {
            super::logs::stderr(
                "error",
                "cloud_backup",
                json!({"event":"writer_archive_initial_base_failed","code":"internal_error"})
                    .to_string(),
            );
        }
    }

    /// Decision 22(e): a DD-009 disposable writer's first baseline
    /// publication on a post-bind worker, so its router serves while the
    /// worker runs (S7 A01). Returns at once.
    #[doc(hidden)]
    pub fn spawn_initial_archive_base(&self) -> tokio::task::JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move { service.initialize_archive_base().await })
    }

    /// Blocking startup enrollment, immediately after choosing writer serve mode.
    #[doc(hidden)]
    pub fn with_writer_authority(self, mut authority: WriterAuthority) -> Result<Self, String> {
        if self.serve.mode != super::ServeMode::Writer {
            return Err("invalid_arguments: writer authority needs --serve-mode writer".into());
        }
        let sequence = self
            .database
            .try_read()
            .map_err(|_| "internal_error: cannot inspect the startup database".to_owned())?
            .as_ref()
            .map(|database| database.sequence);
        if let Some(image) = authority.image.take() {
            return disposable::claim(self, authority, image, sequence);
        }
        let fence = claim_prepared(
            authority.store,
            self.lineage,
            sequence,
            authority.prepared,
            authority.binding.as_deref(),
        )?
        .with_target(authority.target);
        self.with_writer_fence(fence)
            .map_err(|_| "internal_error: cannot install writer authority".into())
    }

    #[doc(hidden)]
    pub async fn recheck_writer_authority(
        &self,
        interval: Duration,
        stop: watch::Receiver<bool>,
    ) -> Result<(), String> {
        recheck_parked(
            self.writer_fence.clone(),
            interval,
            stop,
            monitor_park,
            Some(self),
        )
        .await
    }
}

#[cfg(test)]
pub(super) async fn recheck_for_measurement(
    fence: WriterFence,
    interval: Duration,
    stop: watch::Receiver<bool>,
) -> Result<(), String> {
    recheck(fence, interval, stop).await
}

#[cfg(test)]
async fn recheck(
    fence: WriterFence,
    interval: Duration,
    stop: watch::Receiver<bool>,
) -> Result<(), String> {
    recheck_parked(fence, interval, stop, monitor_park, None).await
}

/// S7 hook item 4, test and fault-barrier builds only: an active control's
/// monitor park point. Parking only delays the next recheck; a control
/// failure fences the writer and ends the monitor with its error
/// (`fence_on_control_failure`).
#[cfg(any(test, feature = "ha-fault-barriers"))]
fn monitor_park() -> Result<(), String> {
    match barrier::control::active() {
        Some(control) => control
            .park_point(barrier::control::Task::Monitor)
            .map_err(|error| format!("ha_control_failed: {error}")),
        None => Ok(()),
    }
}

#[cfg(not(any(test, feature = "ha-fault-barriers")))]
fn monitor_park() -> Result<(), String> {
    Ok(())
}

/// Decision 5 (S2d ruling): a failed monitor park point must not leave the
/// writer serving unrechecked. It fences the writer through the same
/// terminal path as a detected loss (writes answer 503
/// `writer_authority_unavailable` and the stop is signalled), then journals
/// `ha_control_failed`; only then does the monitor end.
fn fence_on_control_failure(fence: &WriterFence, error: &str) {
    // Already fenced, draining or stopped: the writer serves nothing more.
    let _ = fence.transition(State::Fenced);
    let writer_prefix: String = fence
        .authority()
        .map(|(_, claim)| {
            claim
                .writer_id
                .chars()
                .filter(char::is_ascii_hexdigit)
                .take(8)
                .collect()
        })
        .unwrap_or_default();
    super::log_stderr(
        "error",
        "authority",
        json!({
            "event": "ha_control_failed",
            "task": "monitor",
            "writer_prefix": writer_prefix,
            "error": error,
        })
        .to_string(),
    );
}

/// The authority monitor: every `interval` until `stop`, `park`, then one
/// recheck while the fence still serves or waits for its authority.
async fn recheck_parked(
    fence: WriterFence,
    interval: Duration,
    mut stop: watch::Receiver<bool>,
    park: impl Fn() -> Result<(), String> + Send + Sync + 'static,
    service: Option<&Service>,
) -> Result<(), String> {
    let park = std::sync::Arc::new(park);
    loop {
        if !matches!(fence.state(), State::Serving | State::AuthorityUnavailable) || *stop.borrow()
        {
            return Ok(());
        }
        tokio::select! {
            () = tokio::time::sleep(interval) => {}
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    return Ok(());
                }
                continue;
            }
        }
        let fence = fence.clone();
        let park = park.clone();
        let planned = tokio::task::spawn_blocking(move || {
            if let Err(error) = park() {
                fence_on_control_failure(&fence, &error);
                return Err(error);
            }
            if matches!(fence.state(), State::Serving | State::AuthorityUnavailable) {
                let before = fence.state();
                if let Err(error) = fence.archive_authorized()
                    && before != State::AuthorityUnavailable
                    && fence.state() == State::AuthorityUnavailable
                {
                    super::log_stderr(
                        "warn",
                        "authority",
                        json!({"event":"writer_authority_recheck", "code":error.code}).to_string(),
                    );
                }
            }
            Ok::<bool, String>(fence.state() == State::Serving && fence.planned())
        })
        .await
        .map_err(|_| {
            "internal_error: writer authority recheck stopped unexpectedly".to_owned()
        })??;
        if planned
            && !*stop.borrow()
            && let Some(service) = service
            && let Err(error) = service.advance_planned_cut(Duration::from_secs(30)).await
        {
            super::log_stderr(
                "warn",
                "authority",
                json!({
                    "event":"writer_planned_cut_deferred", "reason":error
                })
                .to_string(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{
        authority::{Claim, MaintenanceOutcome, Record, WriterProfile},
        cloud_backup::{
            Blob, Cond, ObjectStore, StoreError,
            fake::{Fault, Memory, Op},
        },
        cloud_recovery::tests::{Env, checkpoint_ha, setup_ha, setup_ha_profiled},
    };
    use std::sync::Arc;

    const KEY: &str = "test/authority.json";
    const LINEAGE: u64 = 0x0123456789abcdef;

    fn setup() -> (Arc<Memory>, AuthorityStore) {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        (memory, store)
    }

    fn refusal(store: AuthorityStore, lineage: Option<u64>, code: &str) {
        let error = claim(store, lineage).err().expect("startup must refuse");
        assert!(error.starts_with(&format!("{code}: ")), "{error}");
    }

    #[test]
    fn fresh_authority_is_claimed_once_and_output_redacts_writer() {
        let (memory, store) = setup();
        let fence = claim(store, Some(LINEAGE)).unwrap();
        assert_eq!(fence.state(), State::Serving);
        assert_eq!(fence.epoch(), Some(1));
        let record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
        let output = summary(&record);
        assert_eq!(output["writer_present"], true);
        assert!(
            !output
                .to_string()
                .contains(record.writer_id.as_ref().unwrap())
        );
        assert!(record.claimed_unix_ms.is_some());
        refusal(
            AuthorityStore::new(memory, "test/".into()),
            Some(LINEAGE),
            "writer_authority_claimed",
        );
    }

    #[test]
    fn startup_refuses_missing_unavailable_invalid_and_wrong_lineage() {
        let (memory, store) = setup();
        memory.remove(KEY);
        refusal(store, Some(LINEAGE), "writer_authority_missing");
        let (memory, store) = setup();
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        refusal(store, Some(LINEAGE), "writer_authority_unavailable");
        let (memory, store) = setup();
        memory.set_raw(KEY, b"not-json");
        refusal(store, Some(LINEAGE), "writer_authority_invalid");
        for lineage in [None, Some(LINEAGE + 1)] {
            let (_, store) = setup();
            refusal(store, lineage, "writer_authority_lineage_mismatch");
        }
    }

    #[test]
    fn startup_refuses_a_claim_until_the_lifecycle_guard_enables_writes() {
        use crate::server::tenant_provisioning::guard::{
            Guards,
            tests::{OPERATION, TENANT, held},
        };
        let (memory, store) = setup();
        held(&memory, "test/", false);
        let before = memory.raw(KEY);
        refusal(store, Some(LINEAGE), "lifecycle_write_disabled");
        assert_eq!(memory.raw(KEY), before, "a refused claim must not write");
        let (memory, store) = setup();
        memory.fault(Op::Get, "lifecycle-guard", Fault::Refuse, 0, 1);
        refusal(store, Some(LINEAGE), "lifecycle_guard_unavailable");
        let (memory, store) = setup();
        memory.set_raw("test/lifecycle-guard.json", b"{}");
        refusal(store, Some(LINEAGE), "lifecycle_guard_invalid");
        // Write-enabled and released guards both let the writer claim.
        let (memory, store) = setup();
        held(&memory, "test/", true);
        assert_eq!(claim(store, Some(LINEAGE)).unwrap().epoch(), Some(1));
        let (memory, store) = setup();
        held(&memory, "test/", false);
        Guards::new(memory.clone(), "test/")
            .release(TENANT, OPERATION)
            .unwrap();
        assert_eq!(claim(store, Some(LINEAGE)).unwrap().epoch(), Some(1));
    }

    /// CR-S5-S2b: `authority init --writer-profile` writes that profile at
    /// creation (`legacy`, the default, writes none), and `init` and `show`
    /// print `writer_profile` only for a marked record, so legacy output and
    /// record bytes are unchanged. A refused value never reaches the store.
    /// DD-009 S7 bootstrap: both also print the record's ETag as observed,
    /// which is not part of the record's bytes.
    #[test]
    fn authority_init_writes_the_requested_profile_and_show_names_it() {
        let os = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
        let run = |memory: &Arc<Memory>, args: &[&str]| {
            authority_command_with(&os(args), |_, _| {
                Ok(connected(memory, &Arc::new(Memory::default())))
            })
        };
        let init = [
            "init",
            "--target-file",
            "target.json",
            "--installation-id",
            "installation",
            "--scope-id",
            "scope",
            "--lineage",
            "0123456789abcdef",
        ];
        let show = ["show", "--target-file", "target.json"];
        let keys = |value: &Value| {
            let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };
        let legacy = [
            "base",
            "epoch",
            "etag",
            "head",
            "installation_id",
            "lineage",
            "phase",
            "revision",
            "schema",
            "scope_id",
            "writer_present",
        ];
        for profile in [&[][..], &["--writer-profile", "legacy"]] {
            let memory = Arc::new(Memory::default());
            let created = run(&memory, &[&init[..], profile].concat()).unwrap();
            assert_eq!(keys(&created), legacy, "{profile:?}");
            let raw = String::from_utf8(memory.raw(KEY).unwrap()).unwrap();
            assert!(!raw.contains("writer_profile"), "{raw}");
            assert!(!raw.contains("etag"), "{raw}");
            let etag = AuthorityStore::new(memory.clone(), "test/".into())
                .read()
                .unwrap()
                .etag;
            assert_eq!(created["etag"], etag, "{profile:?}");
            let shown = run(&memory, &show).unwrap();
            assert_eq!(keys(&shown), legacy, "{profile:?}");
            assert_eq!(shown["etag"], etag, "{profile:?}");
        }
        let memory = Arc::new(Memory::default());
        // S7a finding 1: a disposable target's installation ID is the
        // archive runtime's (16 lowercase hex); the legacy ones above keep
        // the general rule.
        let mut disposable = init;
        assert_eq!(disposable[3], "--installation-id");
        disposable[4] = "fedcba9876543210";
        let created = run(
            &memory,
            &[&disposable[..], &["--writer-profile", "disposable-v1"]].concat(),
        )
        .unwrap();
        assert_eq!(created["writer_profile"], "disposable-v1");
        let record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
        assert_eq!(record.writer_profile, Some(WriterProfile::DisposableV1));
        let shown = run(&memory, &show).unwrap();
        assert_eq!(shown["writer_profile"], "disposable-v1");
        assert_eq!(keys(&shown).len(), legacy.len() + 1);

        let refused = |args: &[&str], says: &str| {
            let error =
                authority_command_with(&os(args), |_, _| -> Result<WriterAuthority, String> {
                    panic!("refused arguments must not reach the store")
                })
                .unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: ") && error.contains(says),
                "{args:?}: {error}"
            );
            assert!(!error.contains("do-not-echo-this-secret"), "{error}");
        };
        let bad = "--writer-profile must be legacy or disposable-v1";
        for value in [
            "Disposable-v1",
            "disposable-v2",
            "",
            "do-not-echo-this-secret",
        ] {
            refused(&[&init[..], &["--writer-profile", value]].concat(), bad);
        }
        refused(
            &[&show[..], &["--writer-profile", "legacy"]].concat(),
            "is not an option of this command",
        );
    }

    fn os(args: &[impl AsRef<str>]) -> Vec<OsString> {
        args.iter()
            .map(|arg| OsString::from(arg.as_ref()))
            .collect()
    }

    /// A fake emulator target whose coordination prefix is `test/`.
    fn target_json() -> Value {
        json!({"account":"devstoreaccount1","container":"vlite-data",
            "coordination_container":"vlite-meta","prefix":"test/",
            "endpoint":"http://127.0.0.1:1/devstoreaccount1","auth":"emulator_shared_key"})
    }

    /// What [`WriterAuthority::connect`] builds for [`target_json`], over
    /// fake coordination (`meta`) and data stores.
    fn connected(meta: &Arc<Memory>, data: &Arc<Memory>) -> WriterAuthority {
        WriterAuthority {
            store: AuthorityStore::new(meta.clone(), "test/".into()),
            target: serde_json::from_value(target_json()).unwrap(),
            sets: Sets::new(meta.clone(), data.clone(), false, "test/".into()),
            prepared: None,
            policy: None,
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: None,
            encryption_key: None,
        }
    }

    const SEED: &str = "0123456789abcdef0123456789abcdef";

    /// One `authority seed-publish`'s inputs: an empty fake target, its
    /// target file, a disposable writer's archive policy file for that
    /// target and an empty staging directory.
    struct Seeding {
        dir: tempfile::TempDir,
        meta: Arc<Memory>,
        data: Arc<Memory>,
    }

    impl Seeding {
        fn new() -> Self {
            let seeding = Self {
                dir: tempfile::tempdir().unwrap(),
                meta: Arc::new(Memory::default()),
                data: Arc::new(Memory::default()),
            };
            std::fs::create_dir(seeding.dir.path().join("staging")).unwrap();
            std::fs::write(
                seeding.dir.path().join("target.json"),
                target_json().to_string(),
            )
            .unwrap();
            seeding.policy(|_| {});
            seeding
        }

        /// Writes `policy.json`: a disposable writer's archive policy for
        /// this target, as `edit` changes it.
        fn policy(&self, edit: impl FnOnce(&mut Value)) {
            let mut policy = json!({"target": target_json(), "enabled": true, "drill_every": 0,
                "archive": {"enabled": true, "interval_secs": 60},
                "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576}});
            edit(&mut policy);
            std::fs::write(self.dir.path().join("policy.json"), policy.to_string()).unwrap();
        }

        fn path(&self, name: &str) -> String {
            self.dir.path().join(name).to_str().unwrap().to_owned()
        }

        /// The arguments of a valid publication.
        fn args(&self) -> Vec<String> {
            let (target, policy, staging) = (
                self.path("target.json"),
                self.path("policy.json"),
                self.path("staging"),
            );
            [
                "seed-publish",
                "--target-file",
                &target,
                "--installation-id",
                "fedcba9876543210",
                "--scope-id",
                "scope",
                "--archive-policy-file",
                &policy,
                "--staging-dir",
                &staging,
                "--seed-id",
                SEED,
                "--dimensions",
                "3",
            ]
            .map(str::to_owned)
            .to_vec()
        }

        /// [`Self::args`] with `flag`'s value replaced by `value`.
        fn with(&self, flag: &str, value: &str) -> Vec<String> {
            let mut args = self.args();
            let at = args.iter().position(|arg| arg == flag).unwrap();
            args[at + 1] = value.to_owned();
            args
        }

        /// Runs `args` against this fake target.
        fn run(&self, args: &[String]) -> Result<Value, String> {
            authority_command_with(&os(args), |target, key| {
                assert_eq!(target, self.dir.path().join("target.json"));
                assert!(key.is_none());
                Ok(connected(&self.meta, &self.data))
            })
        }

        fn authority(&self) -> AuthorityStore {
            AuthorityStore::new(self.meta.clone(), "test/".into())
        }

        /// The staging directory's entries, sorted.
        fn staged(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(self.dir.path().join("staging"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        /// Nothing was seeded or written: the staging directory and both
        /// stores are still empty.
        fn untouched(&self) -> bool {
            self.staged().is_empty() && self.meta.names().is_empty() && self.data.names().is_empty()
        }
    }

    /// DD-009 S5 23(c), wired by S2: `authority seed-publish` seeds the
    /// staging directory, creates the disposable-v1 authority, claims it once
    /// at E=1, publishes the seed head under the admitted policy and prints
    /// the facade's receipt, the same as its create-only receipt file. A
    /// rerun prints that receipt again without a claim or any write.
    #[test]
    fn authority_seed_publish_prints_the_receipt_of_one_disposable_claim() {
        let seeding = Seeding::new();
        let printed = seeding.run(&seeding.args()).unwrap();
        assert_eq!(printed["schema"], "vlite.tenant-seed-publish-receipt/1");
        assert_eq!(printed["epoch"], 1);
        let observed = seeding.authority().read().unwrap();
        let record = &observed.record;
        assert_eq!(
            (record.installation_id.as_str(), record.scope_id.as_str()),
            ("fedcba9876543210", "scope")
        );
        assert_eq!(record.writer_profile, Some(WriterProfile::DisposableV1));
        assert_eq!((record.phase, record.epoch), (Phase::Serving, 1));
        assert!(record.base.is_none());
        assert_eq!(record.writer_id.as_deref(), printed["writer_id"].as_str());
        assert_eq!(json!(record.head), printed["head"]);
        let receipt = format!("{SEED}.seed-publish-receipt.json");
        assert_eq!(
            seeding.staged(),
            [
                receipt.clone(),
                format!("{SEED}.seed-receipt.json"),
                format!("{SEED}.vlite")
            ]
        );
        let file = std::fs::read(seeding.dir.path().join("staging").join(&receipt)).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&file).unwrap(), printed);
        // The seed set names the admitted policy, as a writer's runtime does.
        let policy = super::super::backup_policy::read_writer_policy(
            &seeding.dir.path().join("policy.json"),
        )
        .unwrap();
        let (_, _, ha) = connected(&seeding.meta, &seeding.data)
            .sets
            .resolve_ha_baseline(&seeding.authority())
            .unwrap()
            .unwrap();
        let captured = &ha.manifest.policy;
        assert_eq!(
            captured.sha256,
            super::super::cloud_backup::sha_hex(&serde_json::to_vec(&policy).unwrap())
        );
        assert_eq!(
            (
                captured.retention_enabled,
                captured.keep_sets,
                captured.keep_days
            ),
            (policy.retention_enabled, policy.keep_sets, policy.keep_days)
        );
        assert!(captured.revision_unix_ms.is_some());

        let objects = (seeding.meta.names(), seeding.data.names());
        assert_eq!(seeding.run(&seeding.args()).unwrap(), printed);
        assert_eq!(seeding.authority().read().unwrap(), observed);
        assert_eq!((seeding.meta.names(), seeding.data.names()), objects);
    }

    /// Seed publication's arguments are refused before the target is read
    /// and before anything is seeded or written: a missing required flag;
    /// the protocol's own outputs (`--lineage`, a writer ID), a profile or
    /// an encryption choice, or a listener; a seed ID that is not 32
    /// lowercase hex; and dimensions that are not a supported decimal
    /// integer. No refused value is echoed.
    #[test]
    fn authority_seed_publish_refuses_its_arguments_before_any_effect() {
        let seeding = Seeding::new();
        let refused = |args: &[String], says: &str| {
            let error =
                authority_command_with(&os(args), |_, _| -> Result<WriterAuthority, String> {
                    panic!("refused arguments must not reach the target")
                })
                .unwrap_err();
            assert!(error.starts_with(says), "{args:?}: {error}");
            assert!(!error.contains("do-not-echo-this-secret"), "{error}");
        };
        for flag in [
            "--target-file",
            "--installation-id",
            "--scope-id",
            "--archive-policy-file",
            "--staging-dir",
            "--seed-id",
            "--dimensions",
        ] {
            let mut args = seeding.args();
            let at = args.iter().position(|arg| arg == flag).unwrap();
            args.drain(at..at + 2);
            refused(&args, &format!("invalid_arguments: {flag} is required"));
        }
        for flag in [
            "--lineage",
            "--writer-id",
            "--writer-profile",
            "--encryption-key-file",
            "--secret-ref",
            "--bind",
        ] {
            let args = [
                seeding.args(),
                vec![flag.into(), "do-not-echo-this-secret".into()],
            ]
            .concat();
            refused(&args, "invalid_arguments: argument 15 is not an option");
        }
        for seed_id in [
            SEED.to_uppercase(),
            SEED[1..].to_owned(),
            format!("{SEED}0"),
            format!("g{}", &SEED[1..]),
            "do-not-echo-this-secret".to_owned(),
        ] {
            refused(
                &seeding.with("--seed-id", &seed_id),
                "invalid_arguments: --seed-id must be 32 lowercase hexadecimal characters",
            );
        }
        for dimensions in ["", "x", "-1", "+3", "3.0", " 3", "do-not-echo-this-secret"] {
            refused(
                &seeding.with("--dimensions", dimensions),
                "invalid_arguments: --dimensions must be a decimal integer",
            );
        }
        for dimensions in ["0", "65537", "99999999999999999999999"] {
            refused(
                &seeding.with("--dimensions", dimensions),
                "seed_configuration_unsupported: seed dimensions are unsupported",
            );
        }
        assert!(seeding.untouched());
    }

    /// Seed publication runs under a disposable writer's archive policy for
    /// its own target, admitted as a writer's start admits it, before
    /// anything is seeded or written: an unreadable or disabled policy, one
    /// without a disposable budget and one for another target are refused,
    /// and the staging directory and both stores stay empty.
    #[test]
    fn authority_seed_publish_admits_only_a_disposable_policy_of_its_own_target() {
        type Edit = fn(&mut Value);
        let cases: [(Edit, &str); 4] = [
            (
                |policy| *policy = json!("not a policy"),
                "invalid_arguments: archive_policy_invalid: invalid or unavailable archive policy file",
            ),
            (
                |policy| {
                    policy["enabled"] = json!(false);
                    policy.as_object_mut().unwrap().remove("disposable_writer");
                },
                "invalid_arguments: archive_policy_invalid: enabled and archive.enabled must both be true",
            ),
            (
                |policy| {
                    policy.as_object_mut().unwrap().remove("disposable_writer");
                },
                "invalid_arguments: archive_policy_invalid: seed publication needs a disposable writer policy",
            ),
            (
                |policy| policy["target"]["prefix"] = json!("other/"),
                "writer_authority_target_mismatch: ",
            ),
        ];
        for (edit, says) in cases {
            let seeding = Seeding::new();
            seeding.policy(edit);
            let error = seeding.run(&seeding.args()).unwrap_err();
            assert!(error.starts_with(says), "{error}");
            assert!(seeding.untouched(), "{says}");
        }
        let seeding = Seeding::new();
        std::fs::remove_file(seeding.dir.path().join("policy.json")).unwrap();
        let error = seeding.run(&seeding.args()).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments: archive_policy_invalid: "),
            "{error}"
        );
        assert!(seeding.untouched());
    }

    /// The CLI checks the lifecycle guard beside the authority record, as a
    /// writer's claim does: a guard holding writes refuses the publication
    /// before its claim, and nothing is published until it is released.
    #[test]
    fn authority_seed_publish_is_refused_while_the_lifecycle_guard_holds_writes() {
        use crate::server::tenant_provisioning::guard::{
            Guards,
            tests::{OPERATION, TENANT, held},
        };
        let seeding = Seeding::new();
        held(&seeding.meta, "test/", false);
        let error = seeding.run(&seeding.args()).unwrap_err();
        assert!(error.starts_with("lifecycle_write_disabled: "), "{error}");
        let record = seeding.authority().read().unwrap().record;
        assert_eq!(
            (record.writer_id, record.phase, record.head),
            (None, Phase::Recovering, None)
        );
        assert!(seeding.data.names().is_empty(), "nothing was published");
        Guards::new(seeding.meta.clone(), "test/")
            .release(TENANT, OPERATION)
            .unwrap();
        let printed = seeding.run(&seeding.args()).unwrap();
        assert_eq!(printed["epoch"], 1);
    }

    /// The S7 R02 path in memory: a seed publication, then the managed
    /// transfer at T (`prepare_transfer`: the seed head becomes the E=2
    /// base), then a disposable-v1 start restores exactly that seed into a
    /// fresh attempt: no records, at the seed's dimensions.
    #[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
    #[test]
    fn a_published_seed_is_the_base_a_disposable_writer_restores_after_the_transfer() {
        let seeding = Seeding::new();
        let printed = seeding.run(&seeding.args()).unwrap();
        let store = seeding.authority();
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("writer-images");
        image::inject_free_bytes(&root, Some(u64::MAX));
        let mut authority = connected(&seeding.meta, &seeding.data);
        authority.set_capacity_file(Some(super::disposable::tests::capacity_ready(
            &root,
            seeding.dir.path(),
        )));
        authority
            .validate_archive_policy(&seeding.dir.path().join("policy.json"))
            .unwrap();
        let report = authority.prepare_image(&root).unwrap();
        let head = &printed["head"];
        assert_eq!(report["set_id"], head["set_id"]);
        assert_eq!(report["epoch"], 1);
        assert_eq!(report["sequence"], head["sequence"]);
        let (database, _) = authority.image_paths().unwrap();
        let restored = crate::Database::open(&database).unwrap();
        assert!(restored.is_empty());
        assert_eq!(restored.dimensions(), 3);
    }

    /// Counts the authority record's writes over a fake store.
    struct Puts {
        memory: Arc<Memory>,
        count: std::sync::atomic::AtomicUsize,
    }

    impl ObjectStore for Puts {
        fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
            self.memory.get(name, max)
        }

        fn download(
            &self,
            name: &str,
            out: &mut dyn std::io::Write,
            max: u64,
        ) -> Result<u64, StoreError> {
            self.memory.download(name, out, max)
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            if name.ends_with("authority.json") {
                self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            self.memory.put(name, bytes, cond)
        }

        fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
            self.put(name, &std::fs::read(path).unwrap(), cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            self.memory.delete(name)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            self.memory.list(prefix)
        }
    }

    impl Seeding {
        /// `authority show` of this fake target.
        fn show(&self) -> Value {
            self.run(&[
                "show".into(),
                "--target-file".into(),
                self.path("target.json"),
            ])
            .unwrap()
        }

        /// The (epoch, revision, ETag) one `show` prints.
        fn expected(shown: &Value) -> (String, String, String) {
            (
                shown["epoch"].to_string(),
                shown["revision"].as_str().unwrap().to_owned(),
                shown["etag"].as_str().unwrap().to_owned(),
            )
        }

        /// `authority prepare-transfer` with `expected` (epoch, revision,
        /// ETag) against this fake target, and how many times it wrote the
        /// authority record.
        fn prepare_transfer(
            &self,
            (epoch, revision, etag): (&str, &str, &str),
        ) -> (Result<Value, String>, usize) {
            let puts = Arc::new(Puts {
                memory: self.meta.clone(),
                count: Default::default(),
            });
            let target = self.path("target.json");
            let args = [
                "prepare-transfer",
                "--target-file",
                &target,
                "--expected-epoch",
                epoch,
                "--expected-revision",
                revision,
                "--expected-etag",
                etag,
            ];
            let result = authority_command_with(&os(&args), |target, key| {
                assert_eq!(target, self.dir.path().join("target.json"));
                assert!(key.is_none());
                let mut authority = connected(&self.meta, &self.data);
                authority.store = AuthorityStore::new(puts.clone(), "test/".into());
                Ok(authority)
            });
            (result, puts.count.load(std::sync::atomic::Ordering::SeqCst))
        }
    }

    /// DD-009 S7 bootstrap (coordinator ruling): `authority prepare-transfer`
    /// takes the epoch, revision and ETag of one `authority show` and makes
    /// exactly one transfer CAS: E+1, `Recovering`, the head frozen as the
    /// base, no writer. It prints the CAS's result and its readback, equal,
    /// which the next `show` prints too. The same expectation again is
    /// stale: refused before any write.
    #[test]
    fn authority_prepare_transfer_is_one_cas_from_one_show() {
        let seeding = Seeding::new();
        let printed = seeding.run(&seeding.args()).unwrap();
        let shown = seeding.show();
        assert_eq!(shown["etag"], seeding.authority().read().unwrap().etag);
        let (epoch, revision, etag) = Seeding::expected(&shown);
        let expected = (epoch.as_str(), revision.as_str(), etag.as_str());
        let (result, puts) = seeding.prepare_transfer(expected);
        let result = result.unwrap();
        assert_eq!(puts, 1);
        assert_eq!(result["cas"], result["readback"]);
        let record = &result["readback"]["record"];
        assert_eq!(record["epoch"], 2);
        assert_eq!(record["phase"], "recovering");
        assert_eq!(record["base"], printed["head"]);
        for absent in ["head", "writer_id", "claimed_unix_ms"] {
            assert_eq!(record[absent], Value::Null, "{absent}");
        }
        assert_eq!(record["writer_profile"], "disposable-v1");
        let after = seeding.authority().read().unwrap();
        assert_eq!(
            result["readback"],
            json!({"record": after.record, "etag": after.etag})
        );
        let again = seeding.show();
        assert_eq!(again["epoch"], 2);
        assert_eq!(again["phase"], "recovering");
        assert_eq!(again["etag"], result["readback"]["etag"]);
        let (stale, puts) = seeding.prepare_transfer(expected);
        let error = stale.unwrap_err();
        assert!(error.starts_with("authority_mismatch: "), "{error}");
        assert_eq!(puts, 0);
        assert_eq!(seeding.authority().read().unwrap(), after);
    }

    /// The shared CAS (DD-009 S7 bootstrap) the S2d control also runs: what
    /// its caller does not admit is refused before any write, like a stale
    /// expectation, and the steps the control journals arrive in order (the
    /// observation, the CAS, its readback), with nothing after a refusal.
    #[test]
    fn the_shared_transfer_cas_refuses_what_its_caller_does_not_admit_and_reports_each_step() {
        use super::bootstrap::{Expected, Refused, Step, prepare_transfer_once};
        use std::sync::atomic::Ordering::SeqCst;
        let seeding = Seeding::new();
        seeding.run(&seeding.args()).unwrap();
        let observed = seeding.authority().read().unwrap();
        let puts = Arc::new(Puts {
            memory: seeding.meta.clone(),
            count: Default::default(),
        });
        let store = AuthorityStore::new(puts.clone(), "test/".into());
        let expected = Expected {
            epoch: observed.record.epoch,
            revision: &observed.record.revision,
            etag: &observed.etag,
            binding: None,
        };
        let name = |step: Step<'_>| match step {
            Step::Observed(_) => "observed",
            Step::Cas(_) => "cas",
            Step::Readback(_) => "readback",
        };
        let mut steps = Vec::new();
        let refused = prepare_transfer_once(
            &store,
            &expected,
            |seen| {
                assert_eq!(*seen, observed);
                false
            },
            |step| steps.push(name(step)),
        );
        assert!(
            matches!(&refused, Err(Refused::Mismatch(seen)) if *seen == observed),
            "{refused:?}"
        );
        assert_eq!(steps, ["observed"]);
        assert_eq!(puts.count.load(SeqCst), 0);
        steps.clear();
        let (cas, readback) =
            prepare_transfer_once(&store, &expected, |_| true, |step| steps.push(name(step)))
                .unwrap();
        assert_eq!(cas, readback);
        assert_eq!(cas.record.epoch, 2);
        assert_eq!(steps, ["observed", "cas", "readback"]);
        assert_eq!(puts.count.load(SeqCst), 1);
    }

    /// A stale expectation, in its epoch, its revision or only its ETag, is
    /// `authority_mismatch` (the S2d control's code) before any write. Only
    /// this comparison refuses a stale ETag: the CAS itself is conditioned on
    /// the ETag it reads.
    #[test]
    fn authority_prepare_transfer_refuses_a_stale_expectation_before_any_write() {
        let seeding = Seeding::new();
        seeding.run(&seeding.args()).unwrap();
        let (epoch, revision, etag) = Seeding::expected(&seeding.show());
        let observed = seeding.authority().read().unwrap();
        let other = "f".repeat(32);
        assert_ne!(other, revision);
        for (case, expected) in [
            ("epoch", ("2", revision.as_str(), etag.as_str())),
            ("revision", (epoch.as_str(), other.as_str(), etag.as_str())),
            ("etag", (epoch.as_str(), revision.as_str(), "\"0x0\"")),
        ] {
            let (result, puts) = seeding.prepare_transfer(expected);
            let error = result.unwrap_err();
            assert!(error.starts_with("authority_mismatch: "), "{case}: {error}");
            assert_eq!(puts, 0, "{case}");
            assert_eq!(seeding.authority().read().unwrap(), observed, "{case}");
        }
    }

    /// An unknown outcome is `transfer_unresolved` and is never retried: the
    /// CAS's answer lost and every read after it refused, or the CAS
    /// confirmed and its readback refused. Either way exactly one write was
    /// sent, and it applied.
    #[test]
    fn authority_prepare_transfer_reports_an_unknown_outcome_without_retrying() {
        for answer_lost in [true, false] {
            let seeding = Seeding::new();
            seeding.run(&seeding.args()).unwrap();
            let (epoch, revision, etag) = Seeding::expected(&seeding.show());
            if answer_lost {
                seeding.meta.fault(Op::Put, KEY, Fault::After, 0, 1);
            }
            // The observation is read; every read after the CAS is refused.
            let refused_reads = if answer_lost { 2 } else { 1 };
            seeding
                .meta
                .fault(Op::Get, KEY, Fault::Refuse, 1, refused_reads);
            let (result, puts) = seeding.prepare_transfer((&epoch, &revision, &etag));
            let error = result.unwrap_err();
            assert!(
                error.starts_with("transfer_unresolved: "),
                "{answer_lost}: {error}"
            );
            assert!(error.contains("never retried"), "{error}");
            assert_eq!(puts, 1, "{answer_lost}");
            let after = seeding.authority().read().unwrap().record;
            assert_eq!((after.epoch, after.phase), (2, Phase::Recovering));
        }
    }

    /// A CAS lost to a rival is `authority_cas`, a refusal, not an unknown
    /// outcome; a record changed between the CAS and its readback is
    /// `readback_changed`. Neither is retried.
    #[test]
    fn authority_prepare_transfer_reports_a_lost_cas_and_a_changed_readback_once() {
        for changed in [false, true] {
            let seeding = Seeding::new();
            seeding.run(&seeding.args()).unwrap();
            let (epoch, revision, etag) = Seeding::expected(&seeding.show());
            let rival = seeding.authority();
            let advance = move || {
                let current = rival.read().unwrap();
                rival
                    .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                    .unwrap();
            };
            if changed {
                // After the observation (0) and the CAS (1), before the readback.
                seeding.meta.hook_nth(2, advance);
            } else {
                seeding.meta.hook(Op::Put, KEY, advance);
            }
            let (result, puts) = seeding.prepare_transfer((&epoch, &revision, &etag));
            let error = result.unwrap_err();
            let code = if changed {
                "readback_changed: "
            } else {
                "authority_cas: Lost; "
            };
            assert!(error.starts_with(code), "{error}");
            assert_eq!(puts, 1, "{changed}");
            let epoch = seeding.authority().read().unwrap().record.epoch;
            assert_eq!(epoch, if changed { 3 } else { 2 });
        }
    }

    /// The coordinator's ruling on decision 3 (review 69104bc4 F4, carried to
    /// the shared CAS): an unknown CAS outcome is settled only by its own
    /// record read back. Read back as any other record, it is
    /// `transfer_unresolved`, never `authority_cas: Lost`. Unchanged, the
    /// request may yet land; changed, its own write may have applied first
    /// and been overwritten. The cases: sent and not applied (unchanged);
    /// applied, then a rival's transfer before the readback (overwritten);
    /// not applied, while a rival's barrier rewrote the expected record
    /// (rewritten). One write each, never retried.
    #[test]
    fn authority_prepare_transfer_settles_an_unknown_cas_only_on_its_own_record() {
        let mut outcomes = Vec::new();
        for (case, fault) in [
            ("unchanged", Fault::Before),
            ("overwritten", Fault::After),
            ("rewritten", Fault::Before),
        ] {
            let seeding = Seeding::new();
            seeding.run(&seeding.args()).unwrap();
            let (epoch, revision, etag) = Seeding::expected(&seeding.show());
            seeding.meta.fault(Op::Put, KEY, fault, 0, 1);
            let rival = seeding.authority();
            // After the observation (0) and the CAS (1), before its readback.
            match case {
                "overwritten" => seeding.meta.hook_nth(2, move || {
                    let current = rival.read().unwrap();
                    rival
                        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                        .unwrap();
                }),
                "rewritten" => seeding.meta.hook_nth(2, move || {
                    rival.barrier().unwrap().unwrap();
                }),
                _ => {}
            }
            let (result, puts) = seeding.prepare_transfer((&epoch, &revision, &etag));
            let error = result.unwrap_err();
            let code = error.split("; ").next().unwrap_or_default().to_owned();
            let after = seeding.authority().read().unwrap();
            outcomes.push((case, code, puts, after.record.epoch, after.etag == etag));
        }
        let unresolved = "transfer_unresolved: the CAS outcome is unknown and it is never retried";
        assert_eq!(
            outcomes,
            [
                ("unchanged", unresolved.to_owned(), 1, 1, true),
                ("overwritten", unresolved.to_owned(), 1, 3, false),
                ("rewritten", unresolved.to_owned(), 1, 1, false),
            ]
        );
    }

    /// `authority prepare-transfer`'s arguments are checked before the target
    /// is read: each of its four required flags; an epoch that is not a
    /// positive decimal integer; a revision that is not 32 lowercase hex; an
    /// ETag that is empty, longer than 256 characters or holds a control
    /// character; another verb's option; a repeated flag.
    #[test]
    fn authority_prepare_transfer_refuses_its_arguments_before_the_store() {
        let complete: Vec<String> = [
            "prepare-transfer",
            "--target-file",
            "target.json",
            "--expected-epoch",
            "1",
            "--expected-revision",
            "0123456789abcdef0123456789abcdef",
            "--expected-etag",
            "\"0x1\"",
        ]
        .map(str::to_owned)
        .to_vec();
        let run = |args: &[String]| {
            authority_command_with(&os(args), |_, _| -> Result<WriterAuthority, String> {
                Err("reached the store".into())
            })
        };
        let refused = |args: &[String], says: &str| {
            let error = run(args).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: ") && error.contains(says),
                "{args:?}: {error}"
            );
        };
        let with = |flag: &str, value: &str| {
            let mut args = complete.clone();
            let at = args.iter().position(|arg| arg == flag).unwrap();
            args[at + 1] = value.to_owned();
            args
        };
        assert_eq!(run(&complete).unwrap_err(), "reached the store");
        for at in [1, 3, 5, 7] {
            let mut args = complete.clone();
            let flag = args.remove(at);
            args.remove(at);
            refused(&args, &format!("{flag} is required"));
        }
        for epoch in [
            "0",
            "-1",
            "+1",
            "1.0",
            "",
            " 1",
            "x",
            "18446744073709551616",
        ] {
            refused(
                &with("--expected-epoch", epoch),
                "--expected-epoch must be a positive decimal integer",
            );
        }
        for revision in [
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "g123456789abcdef0123456789abcdef",
            "",
        ] {
            refused(
                &with("--expected-revision", revision),
                "--expected-revision must be 32 lowercase hexadecimal characters",
            );
        }
        let long = "e".repeat(257);
        for etag in ["", long.as_str(), "\"0x1\"\n", "\"0x\t1\""] {
            refused(
                &with("--expected-etag", etag),
                "--expected-etag must be 1 to 256 characters without controls",
            );
        }
        assert_eq!(
            run(&with("--expected-etag", &long[1..])).unwrap_err(),
            "reached the store"
        );
        let extra = |more: &[&str]| {
            let mut args = complete.clone();
            args.extend(more.iter().map(|arg| (*arg).to_owned()));
            args
        };
        refused(
            &extra(&["--lineage", "0123456789abcdef"]),
            "is not an option of this command",
        );
        refused(
            &extra(&["--expected-epoch", "1"]),
            "is given more than once",
        );
        refused(
            &extra(&["--expected-etag"]),
            "--expected-etag needs a value",
        );
    }

    /// The S7 R02 bootstrap in memory, through the commands: a seed
    /// publication, one `show`, `prepare-transfer` from it, then a
    /// disposable-v1 start at E=2 restores the seed and claims once.
    #[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
    #[test]
    fn a_seed_published_and_transferred_by_the_commands_is_restored_and_claimed() {
        let seeding = Seeding::new();
        let printed = seeding.run(&seeding.args()).unwrap();
        let (epoch, revision, etag) = Seeding::expected(&seeding.show());
        seeding
            .prepare_transfer((&epoch, &revision, &etag))
            .0
            .unwrap();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("writer-images");
        image::inject_free_bytes(&root, Some(u64::MAX));
        let mut authority = connected(&seeding.meta, &seeding.data);
        authority.set_capacity_file(Some(super::disposable::tests::capacity_ready(
            &root,
            seeding.dir.path(),
        )));
        authority
            .validate_archive_policy(&seeding.dir.path().join("policy.json"))
            .unwrap();
        let report = authority.prepare_image(&root).unwrap();
        assert_eq!(report["set_id"], printed["head"]["set_id"]);
        let (database, _) = authority.image_paths().unwrap();
        let service = enroll(&database, authority).unwrap();
        assert_eq!(service.writer_fence.epoch(), Some(2));
        // Claimed: the phase stays `recovering` until the first head.
        let shown = seeding.show();
        assert_eq!(shown["epoch"], 2);
        assert_eq!(shown["phase"], "recovering");
        assert_eq!(shown["writer_present"], true);
        assert_eq!(shown["base"], printed["head"]);
        assert_eq!(shown["head"], Value::Null);
    }

    /// CR-S5-S2a: a legacy writer refuses a record marked `disposable-v1`
    /// before its claim. With or without a base, nothing is restored, pinned,
    /// read from a set or written, and the local database is untouched.
    #[test]
    fn legacy_writer_refuses_a_disposable_profile_record_before_any_effect() {
        let marked = Some(WriterProfile::DisposableV1);
        let mismatch = |error: String| {
            assert!(error.starts_with("writer_profile_mismatch: "), "{error}");
            assert!(error.contains("disposable-v1"), "{error}");
        };
        let memory = Arc::new(Memory::default());
        let fresh = || {
            let store = AuthorityStore::new(memory.clone(), "test/".into());
            if memory.raw(KEY).is_none() {
                store
                    .create_profiled("installation", "scope", "0123456789abcdef", marked)
                    .unwrap();
            }
            store
        };
        let before = {
            fresh();
            memory.raw(KEY)
        };
        mismatch(claim(fresh(), Some(LINEAGE)).err().unwrap());
        assert_eq!(memory.raw(KEY), before, "a refused claim must not write");

        for (with_base, existing) in [(false, false), (true, false), (true, true)] {
            let (env, store, _) = setup_ha_profiled(marked);
            let mut authority = prepared(&env, &store);
            if !with_base {
                // A fresh marked record and no database: the profile refusal
                // comes before the missing-database one.
                authority.store = fresh();
            }
            let key = format!("vlite/prod/sets/{}/record.json", env.set_id);
            env.meta.hook(Op::Get, &key, || {
                panic!("a refused writer accessed the set")
            });
            let database = env.dir.path().join("writer.vlite");
            if existing {
                std::fs::write(&database, b"local bytes").unwrap();
            }
            let entries = || {
                let mut names: Vec<_> = std::fs::read_dir(env.dir.path())
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .collect();
                names.sort();
                names
            };
            let (files, record) = (entries(), env.meta.raw("vlite/prod/authority.json"));
            mismatch(authority.prepare_database(&database).unwrap_err());
            assert_eq!(entries(), files, "{with_base} {existing}");
            assert_eq!(env.meta.raw("vlite/prod/authority.json"), record);
            if existing {
                assert_eq!(std::fs::read(&database).unwrap(), b"local bytes");
            }
            assert_eq!(env.pins(), 0);
        }
    }

    fn prepared(env: &Env, store: &AuthorityStore) -> WriterAuthority {
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        let (objects, prefix) = env.sets.coordination();
        WriterAuthority {
            store: AuthorityStore::new(objects, prefix),
            sets: env.sets.clone(),
            target: serde_json::from_slice(
                &std::fs::read(env.dir.path().join("target.json")).unwrap(),
            )
            .unwrap(),
            prepared: None,
            policy: None,
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: None,
            encryption_key: None,
        }
    }

    pub(super) fn enroll(database: &Path, authority: WriterAuthority) -> Result<Service, String> {
        Service::try_new(crate::Database::open(database).unwrap())
            .unwrap()
            .with_serve_mode(super::super::ServeMode::Writer)
            .unwrap()
            .with_writer_authority(authority)
    }

    pub(super) const OP: &str = "0123456789abcdef0123456789abcdef";

    pub(super) fn attached(env: &Env) -> WriterAuthority {
        let (objects, prefix) = env.sets.coordination();
        WriterAuthority {
            store: AuthorityStore::new(objects, prefix),
            sets: env.sets.clone(),
            target: serde_json::from_slice(
                &std::fs::read(env.dir.path().join("target.json")).unwrap(),
            )
            .unwrap(),
            prepared: None,
            policy: None,
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: None,
            encryption_key: None,
        }
    }

    /// The serving writer's file (archived to 6) plus garbage and one
    /// unarchived write (99).
    pub(super) fn serving_writer(env: &Env, store: &AuthorityStore, owner: &Claim) -> PathBuf {
        checkpoint_ha(env, store, owner, 5..=6);
        let database = env.dir.path().join("writer.vlite");
        std::fs::copy(env.dir.path().join("source.vlite"), &database).unwrap();
        let mut db = crate::Database::open(&database).unwrap();
        let payload = vec![b'x'; 4096];
        for id in 100..=140 {
            db.put(id, &[1.0, 2.0, 3.0], &payload).unwrap();
        }
        for id in 100..=140 {
            db.delete(id).unwrap();
        }
        db.put(99, &[1.0, 2.0, 3.0], b"unarchived").unwrap();
        db.close().unwrap();
        database
    }

    /// [`serving_writer`], then a `Frozen` handoff on the authority.
    fn frozen_writer(env: &Env, store: &AuthorityStore, owner: &Claim) -> (PathBuf, Observed) {
        let database = serving_writer(env, store, owner);
        let serving = store.read().unwrap();
        let frozen = store
            .maintenance_freeze(&serving, serving.record.epoch, &serving.record.revision, OP)
            .unwrap();
        (database, frozen)
    }

    fn ready(store: &AuthorityStore, frozen: &Observed, database: &Path, compacted: bool) {
        let (sha, _) = super::super::cloud_backup::hash_file(database).unwrap();
        let sequence = crate::maintenance::inspect_detail(database)
            .unwrap()
            .inspection
            .commits;
        let outcome = if compacted {
            MaintenanceOutcome::Compacted
        } else {
            MaintenanceOutcome::Original
        };
        store
            .maintenance_ready(frozen, OP, sequence, &sha, outcome)
            .unwrap();
    }

    #[test]
    fn a_ready_maintenance_handoff_starts_from_the_installed_file_once() {
        for compacted in [false, true] {
            let (env, store, owner) = setup_ha();
            let (database, frozen) = frozen_writer(&env, &store, &owner);
            let before = std::fs::metadata(&database).unwrap().len();
            if compacted {
                let staging = env.dir.path().join("compaction-staging");
                let candidate = env.dir.path().join("candidate.vlite");
                let report = crate::maintenance::compact_identity_preserving(
                    &database, &staging, &candidate, true,
                )
                .unwrap();
                assert!(report.candidate_bytes < before);
                std::fs::remove_file(&database).unwrap();
                std::fs::rename(&candidate, &database).unwrap();
                std::fs::remove_dir_all(&staging).unwrap();
            }
            ready(&store, &frozen, &database, compacted);
            let mut authority = attached(&env);
            let report = authority.prepare_database(&database).unwrap().unwrap();
            assert_eq!(report["maintenance"], OP, "{compacted}");
            assert_eq!(
                report["outcome"],
                if compacted { "compacted" } else { "original" }
            );
            assert_eq!(env.pins(), 0, "no archived base is restored");
            assert!(
                !database
                    .with_file_name("writer.vlite.superseded-epoch1")
                    .exists()
            );
            let service = enroll(&database, authority).unwrap();
            assert_eq!(service.writer_fence.epoch(), Some(2));
            assert!(service.writer_fence.needs_fresh_base());
            let record = store.read().unwrap().record;
            assert!(record.maintenance.is_none(), "the handoff is single-use");
            assert!(record.writer_id.is_some());
            drop(service);
            let db = crate::Database::open_read_only(&database).unwrap();
            assert_eq!(db.get(99).unwrap().unwrap().payload, b"unarchived");
            assert!(db.get(6).unwrap().is_some() && db.get(100).unwrap().is_none());
            db.close().unwrap();
            if compacted {
                assert!(std::fs::metadata(&database).unwrap().len() < before);
            }
            // Consumed: the same file cannot be claimed again.
            let error = attached(&env).prepare_database(&database).err();
            let error = match error {
                Some(error) => error,
                None => enroll(&database, attached(&env)).err().unwrap(),
            };
            assert!(error.starts_with("writer_authority_claimed:"), "{error}");
        }
    }

    #[test]
    fn maintenance_refusals_leave_the_file_and_authority_unchanged() {
        for case in ["frozen", "digest", "missing", "directory"] {
            let (env, store, owner) = setup_ha();
            let (database, frozen) = frozen_writer(&env, &store, &owner);
            if case != "frozen" {
                ready(&store, &frozen, &database, false);
            }
            match case {
                "digest" => {
                    let mut db = crate::Database::open(&database).unwrap();
                    db.put(98, &[1.0, 2.0, 3.0], b"after ready").unwrap();
                    db.close().unwrap();
                }
                "missing" => std::fs::remove_file(&database).unwrap(),
                "directory" => {
                    std::fs::remove_file(&database).unwrap();
                    std::fs::create_dir(&database).unwrap();
                }
                _ => {}
            }
            let bytes = std::fs::read(&database).ok();
            let record = env.meta.raw("vlite/prod/authority.json");
            let error = attached(&env).prepare_database(&database).unwrap_err();
            let code = if case == "frozen" {
                "writer_maintenance_in_progress:"
            } else {
                "writer_maintenance_mismatch:"
            };
            assert!(error.starts_with(code), "{case}: {error}");
            assert_eq!(std::fs::read(&database).ok(), bytes, "{case}");
            assert_eq!(env.meta.raw("vlite/prod/authority.json"), record, "{case}");
            assert_eq!(env.pins(), 0, "{case}");
            assert_eq!(
                WriterAuthority::refusal_line(&error)["status"],
                409,
                "{case}"
            );
        }
    }

    #[test]
    fn a_maintenance_claim_requires_the_verified_handoff() {
        let (env, store, owner) = setup_ha();
        let (database, frozen) = frozen_writer(&env, &store, &owner);
        ready(&store, &frozen, &database, false);
        // A start prepared before the handoff became ready cannot claim it.
        let mut stale = attached(&env);
        stale.prepared = Some(Prepared {
            observed: frozen.clone(),
            restored: None,
            maintenance: None,
        });
        let error = enroll(&database, stale).err().unwrap();
        assert!(error.starts_with("writer_maintenance_mismatch:"), "{error}");
        // The ordinary test claim path refuses the handoff too.
        let lineage = crate::maintenance::inspect_detail(&database)
            .unwrap()
            .lineage;
        assert!(claim(attached(&env).store, lineage).is_err());
        assert!(store.read().unwrap().record.maintenance.is_some());
    }

    #[test]
    fn a_discarded_handoff_falls_back_to_the_archived_base() {
        let (env, store, owner) = setup_ha();
        let (database, frozen) = frozen_writer(&env, &store, &owner);
        store.maintenance_discard(&frozen, OP).unwrap();
        let mut authority = attached(&env);
        let report = authority.prepare_database(&database).unwrap().unwrap();
        assert_eq!(report["sequence"], 6);
        assert!(report["superseded"].is_string());
        let service = enroll(&database, authority).unwrap();
        assert_eq!(service.writer_fence.epoch(), Some(3));
        assert!(!service.writer_fence.needs_fresh_base());
    }

    const BOUND: &str = "00112233445566778899aabbccddeeff";
    const REBOUND: &str = "ffeeddccbbaa99887766554433221100";
    const HA_KEY: &str = "vlite/prod/authority.json";

    fn bound(env: &Env, binding: Option<&str>) -> WriterAuthority {
        let mut authority = attached(env);
        authority.set_binding(binding.map(str::to_owned));
        authority
    }

    /// As if the record had been created with `binding`
    /// (`authority init --authority-binding`).
    fn bind_raw(env: &Env, binding: &str) {
        let mut record: Value = serde_json::from_slice(&env.meta.raw(HA_KEY).unwrap()).unwrap();
        record["binding"] = json!(binding);
        env.meta
            .set_raw(HA_KEY, &serde_json::to_vec(&record).unwrap());
    }

    fn assert_binding_refused(error: &str, says: &str) {
        assert!(
            error.starts_with("writer_authority_binding_mismatch: "),
            "{error}"
        );
        assert!(error.contains(says), "{error}");
        assert!(
            !error.contains(BOUND) && !error.contains(REBOUND),
            "{error}"
        );
        assert_eq!(WriterAuthority::refusal_line(error)["status"], 409);
    }

    /// The opt-in template binding: a writer whose `--authority-binding`
    /// differs from the record's (missing, extra or another template) is
    /// refused before any restore, move, pin or authority write; the exact
    /// binding restores, claims and keeps it.
    #[test]
    fn a_binding_mismatch_is_refused_before_any_database_effect() {
        let (env, store, owner) = setup_ha();
        checkpoint_ha(&env, &store, &owner, 5..=6);
        let served = store.read().unwrap();
        let moved = store
            .prepare_transfer_rebinding(
                &served,
                served.record.epoch,
                &served.record.revision,
                Some(BOUND),
            )
            .unwrap();
        let database = env.dir.path().join("writer.vlite");
        std::fs::copy(env.dir.path().join("source.vlite"), &database).unwrap();
        let entries = || {
            let mut names: Vec<_> = std::fs::read_dir(env.dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let (files, bytes, record) = (
            entries(),
            std::fs::read(&database).unwrap(),
            env.meta.raw(HA_KEY),
        );
        for (binding, says) in [
            (None, "this writer has no --authority-binding"),
            (Some(REBOUND), "bound to another template"),
        ] {
            let error = bound(&env, binding)
                .prepare_database(&database)
                .unwrap_err();
            assert_binding_refused(&error, says);
            assert_eq!(entries(), files);
            assert_eq!(std::fs::read(&database).unwrap(), bytes);
            assert_eq!(env.meta.raw(HA_KEY), record);
            assert_eq!(env.pins(), 0);
        }
        let mut authority = bound(&env, Some(BOUND));
        let report = authority.prepare_database(&database).unwrap().unwrap();
        assert!(report["superseded"].is_string());
        let service = enroll(&database, authority).unwrap();
        assert_eq!(service.writer_fence.epoch(), Some(moved.record.epoch));
        assert_eq!(store.read().unwrap().record.binding.as_deref(), Some(BOUND));

        // An unbound record refuses a bound writer, and the legacy unbound
        // writer is unchanged.
        let (env, store, _) = setup_ha();
        let database = env.dir.path().join("writer.vlite");
        let mut authority = prepared(&env, &store);
        authority.set_binding(Some(BOUND.into()));
        let error = authority.prepare_database(&database).unwrap_err();
        assert_binding_refused(&error, "is unbound");
        assert!(!database.exists());
        let mut authority = attached(&env);
        authority.prepare_database(&database).unwrap().unwrap();
        enroll(&database, authority).unwrap();
        assert!(store.read().unwrap().record.binding.is_none());
    }

    /// A start prepared under one binding cannot claim once a new transfer
    /// has replaced it: its claim's CAS is conditioned on the record it
    /// prepared from. The new template then restores and claims.
    #[test]
    fn a_stale_template_cannot_consume_a_newly_transferred_authority() {
        let (env, store, _) = setup_ha();
        let served = store.read().unwrap();
        let first = store
            .prepare_transfer_rebinding(
                &served,
                served.record.epoch,
                &served.record.revision,
                Some(BOUND),
            )
            .unwrap();
        let database = env.dir.path().join("writer.vlite");
        let mut stale = bound(&env, Some(BOUND));
        stale.prepare_database(&database).unwrap().unwrap();
        for refused in [None, Some(BOUND), Some("00")] {
            assert!(
                store
                    .prepare_transfer_rebinding(
                        &first,
                        first.record.epoch,
                        &first.record.revision,
                        refused
                    )
                    .is_err()
            );
        }
        let second = store
            .prepare_transfer_rebinding(
                &first,
                first.record.epoch,
                &first.record.revision,
                Some(REBOUND),
            )
            .unwrap();
        assert!(enroll(&database, stale).is_err());
        assert_eq!(store.read().unwrap(), second);
        let error = bound(&env, Some(BOUND))
            .prepare_database(&database)
            .unwrap_err();
        assert_binding_refused(&error, "bound to another template");
        let mut fresh = bound(&env, Some(REBOUND));
        fresh.prepare_database(&database).unwrap().unwrap();
        let service = enroll(&database, fresh).unwrap();
        assert_eq!(service.writer_fence.epoch(), Some(second.record.epoch));
        assert_eq!(
            store.read().unwrap().record.binding.as_deref(),
            Some(REBOUND)
        );
    }

    /// A maintenance handoff keeps the binding, and its `Ready` handoff is
    /// consumed only by a restart of the exact same template.
    #[test]
    fn a_bound_ready_handoff_is_consumed_only_by_the_same_template() {
        let (env, store, owner) = setup_ha();
        bind_raw(&env, BOUND);
        let (database, frozen) = frozen_writer(&env, &store, &owner);
        assert_eq!(frozen.record.binding.as_deref(), Some(BOUND));
        ready(&store, &frozen, &database, false);
        let (bytes, record) = (std::fs::read(&database).unwrap(), env.meta.raw(HA_KEY));
        for (binding, says) in [(None, "no --authority-binding"), (Some(REBOUND), "another")] {
            let error = bound(&env, binding)
                .prepare_database(&database)
                .unwrap_err();
            assert_binding_refused(&error, says);
            assert_eq!(std::fs::read(&database).unwrap(), bytes);
            assert_eq!(env.meta.raw(HA_KEY), record);
            assert_eq!(env.pins(), 0);
        }
        let mut authority = bound(&env, Some(BOUND));
        let report = authority.prepare_database(&database).unwrap().unwrap();
        assert_eq!(report["maintenance"], OP);
        let service = enroll(&database, authority).unwrap();
        assert_eq!(service.writer_fence.epoch(), Some(2));
        let record = store.read().unwrap().record;
        assert!(record.maintenance.is_none());
        assert_eq!(record.binding.as_deref(), Some(BOUND));
    }

    /// `authority init --authority-binding` writes the binding, `init` and
    /// `show` print it only when present, and `prepare-transfer` of a bound
    /// record needs a fresh `--authority-binding`. A malformed value, or one
    /// with disposable-v1 or another verb, never reaches the store or is
    /// echoed.
    #[test]
    fn authority_commands_write_print_and_replace_the_binding() {
        let meta = Arc::new(Memory::default());
        let run = |args: &[&str]| {
            authority_command_with(&os(args), |_, _| {
                Ok(connected(&meta, &Arc::new(Memory::default())))
            })
        };
        let init = [
            "init",
            "--target-file",
            "target.json",
            "--installation-id",
            "installation",
            "--scope-id",
            "scope",
            "--lineage",
            "0123456789abcdef",
            "--authority-binding",
        ];
        let refused = |args: &[&str], says: &str| {
            let error =
                authority_command_with(&os(args), |_, _| -> Result<WriterAuthority, String> {
                    panic!("refused arguments must not reach the store")
                })
                .unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: ") && error.contains(says),
                "{args:?}: {error}"
            );
            assert!(!error.contains("do-not-echo-this-value"), "{error}");
        };
        let malformed = "--authority-binding must be 32 lowercase hexadecimal characters";
        for bad in ["", "0011", &BOUND.to_uppercase(), "do-not-echo-this-value"] {
            refused(&[&init[..], &[bad]].concat(), malformed);
        }
        refused(
            &[&init[..], &[BOUND, "--writer-profile", "disposable-v1"]].concat(),
            "not supported with --writer-profile disposable-v1",
        );
        refused(
            &[
                "show",
                "--target-file",
                "t.json",
                "--authority-binding",
                BOUND,
            ],
            "is not an option of this command",
        );
        let created = run(&[&init[..], &[BOUND]].concat()).unwrap();
        assert_eq!(created["binding"], BOUND);
        let shown = run(&["show", "--target-file", "target.json"]).unwrap();
        assert_eq!(shown["binding"], BOUND);
        let transfer = |binding: Option<&str>| {
            let shown = run(&["show", "--target-file", "target.json"]).unwrap();
            let epoch = shown["epoch"].to_string();
            let mut args = vec![
                "prepare-transfer".to_owned(),
                "--target-file".into(),
                "target.json".into(),
                "--expected-epoch".into(),
                epoch,
                "--expected-revision".into(),
                shown["revision"].as_str().unwrap().into(),
                "--expected-etag".into(),
                shown["etag"].as_str().unwrap().into(),
            ];
            if let Some(binding) = binding {
                args.extend(["--authority-binding".into(), binding.into()]);
            }
            authority_command_with(&os(&args), |_, _| {
                Ok(connected(&meta, &Arc::new(Memory::default())))
            })
        };
        let before = meta.raw(KEY);
        for binding in [None, Some(BOUND)] {
            let error = transfer(binding).unwrap_err();
            assert!(error.starts_with("authority_cas: Invalid"), "{error}");
            assert_eq!(meta.raw(KEY), before);
        }
        let moved = transfer(Some(REBOUND)).unwrap();
        assert_eq!(moved["cas"]["record"]["binding"], REBOUND);
        assert_eq!(moved["cas"]["record"]["epoch"], 2);
        let record: Record = serde_json::from_slice(&meta.raw(KEY).unwrap()).unwrap();
        assert_eq!(record.binding.as_deref(), Some(REBOUND));
    }

    #[test]
    fn startup_restores_exact_base_and_preserves_superseded_bytes() {
        for archived in [false, true] {
            for existing in [false, true] {
                let (env, store, owner) = setup_ha();
                if archived {
                    checkpoint_ha(&env, &store, &owner, 5..=6);
                }
                let mut authority = prepared(&env, &store);
                let base = store.read().unwrap().record.base.unwrap();
                let database = env.dir.path().join("writer.vlite");
                let original = if existing {
                    std::fs::copy(env.dir.path().join("source.vlite"), &database).unwrap();
                    let mut db = crate::Database::open(&database).unwrap();
                    db.put(99, &[1.0, 2.0, 3.0], b"unarchived").unwrap();
                    db.close().unwrap();
                    Some(std::fs::read(&database).unwrap())
                } else {
                    None
                };
                let report = authority.prepare_database(&database).unwrap().unwrap();
                assert_eq!(report["sequence"], base.sequence);
                assert_eq!(report["lineage"], store.read().unwrap().record.lineage);
                let db = crate::Database::open_read_only(&database).unwrap();
                assert_eq!(db.feed_cursor().unwrap().sequence, base.sequence);
                assert!(db.get(99).unwrap().is_none());
                if archived {
                    assert!(db.get(6).unwrap().is_some());
                }
                db.close().unwrap();
                if let Some(original) = original {
                    assert_eq!(
                        std::fs::read(report["superseded"].as_str().unwrap()).unwrap(),
                        original
                    );
                } else {
                    assert!(report["superseded"].is_null());
                }
                assert_eq!(env.pins(), 0);
                assert!(
                    std::fs::read_dir(env.dir.path()).unwrap().all(|e| !e
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .contains("staging"))
                );
                let service = enroll(&database, authority).unwrap();
                assert_eq!(service.writer_fence.epoch(), Some(2));
            }
        }
    }

    #[test]
    fn base_mismatches_leave_local_database_unchanged() {
        for mismatch in [
            "manifest",
            "set",
            "lineage",
            "epoch",
            "index",
            "chain",
            "sequence",
            "installation",
            "scope",
        ] {
            let (env, store, owner) = setup_ha();
            checkpoint_ha(&env, &store, &owner, 5..=6);
            let mut authority = prepared(&env, &store);
            let mut record = store.read().unwrap().record;
            match mismatch {
                "manifest" => record.base.as_mut().unwrap().manifest_sha256 = "e".repeat(64),
                "set" => {
                    record.base.as_mut().unwrap().set_id =
                        "20261118T000000Z-0123456789abcdef".into()
                }
                "lineage" => record.lineage = "e".repeat(16),
                "epoch" => record.base.as_mut().unwrap().epoch = record.epoch,
                "index" => record.base.as_mut().unwrap().index_sha256 = Some("e".repeat(64)),
                "chain" => record.base.as_mut().unwrap().chain_sha256 = "e".repeat(64),
                "sequence" => record.base.as_mut().unwrap().sequence += 1,
                "installation" => record.installation_id = "other".into(),
                "scope" => record.scope_id = "other".into(),
                _ => unreachable!(),
            }
            env.meta.set_raw(
                "vlite/prod/authority.json",
                &serde_json::to_vec(&record).unwrap(),
            );
            let database = env.dir.path().join("writer.vlite");
            let bytes = b"local forensic bytes";
            std::fs::write(&database, bytes).unwrap();
            let error = authority.prepare_database(&database).unwrap_err();
            assert!(
                error.starts_with("writer_authority_base_mismatch:"),
                "{mismatch}: {error}"
            );
            assert_eq!(std::fs::read(&database).unwrap(), bytes);
            assert!(
                !database
                    .with_file_name("writer.vlite.superseded-epoch1")
                    .exists()
            );
            assert_eq!(env.pins(), 0);
        }
    }

    #[test]
    fn authority_change_after_restore_conflicts_without_retry() {
        for rival_claim in [false, true] {
            let (env, store, _) = setup_ha();
            let mut authority = prepared(&env, &store);
            let database = env.dir.path().join("writer.vlite");
            authority.prepare_database(&database).unwrap();
            let observed = store.read().unwrap();
            if rival_claim {
                store.claim(&observed, 1).unwrap();
            } else {
                let mut record = observed.record;
                record.revision = "e".repeat(32);
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&record).unwrap(),
                );
            }
            let error = enroll(&database, authority).err().unwrap();
            assert!(error.starts_with("writer_authority_conflict:"), "{error}");
        }
    }

    #[test]
    fn unsafe_configurations_are_refused_before_any_set_access() {
        let (env, store, _) = setup_ha();
        let _authority = prepared(&env, &store);
        let key = format!("vlite/prod/sets/{}/record.json", env.set_id);
        env.meta.hook(Op::Get, &key, || {
            panic!("unsafe configuration accessed the set")
        });
        for (persistent, selected, recovery) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let error =
                WriterAuthority::check_database_configuration(persistent, selected, recovery)
                    .unwrap_err();
            assert!(
                error.starts_with("writer_authority_base_unverified:"),
                "{error}"
            );
        }
    }

    #[test]
    fn an_encrypted_writer_restores_its_archived_base_only_with_its_key() {
        use crate::server::backup_policy::{
            Handle,
            tests::{ENCRYPTED_MARKER, archiving, encrypted_ha},
        };
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (env, store) = encrypted_ha(&key, archiving());
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("writer.vlite");
        let writer = |key: Option<crate::EncryptionKey>| {
            let mut authority = WriterAuthority {
                store: AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
                sets: Sets::new(
                    env.meta.clone(),
                    env.data.clone(),
                    false,
                    "vlite/prod/".into(),
                ),
                target: serde_json::from_value(json!({"account":"vlitebackup",
                    "container":"vlite-data","coordination_container":"vlite-meta",
                    "prefix":"vlite/prod/"}))
                .unwrap(),
                prepared: None,
                policy: None,
                image: None,
                memory_bindings: false,
                binding: None,
                capacity_file: None,
                encryption_key: None,
            };
            authority.set_encryption_key(key);
            authority
        };
        for absent_or_wrong in [None, Some(crate::EncryptionKey::from_bytes([8; 32]))] {
            let wrong = absent_or_wrong.is_some();
            let error = writer(absent_or_wrong)
                .prepare_database(&database)
                .unwrap_err();
            assert!(error.starts_with("writer_authority_"), "{wrong}: {error}");
            assert!(!database.exists(), "{wrong}");
        }
        let report = writer(Some(key.clone()))
            .prepare_database(&database)
            .unwrap()
            .unwrap();
        assert_eq!(
            report["sequence"],
            observed.record.head.as_ref().unwrap().sequence
        );
        assert!(crate::Database::open_read_only(&database).is_err());
        let restored = crate::Database::open_read_only_encrypted(&database, &key).unwrap();
        let record = restored.get(1).unwrap().unwrap();
        assert_eq!(record.payload.to_vec(), ENCRYPTED_MARKER);
        let bytes = std::fs::read(&database).unwrap();
        assert!(
            !bytes
                .windows(ENCRYPTED_MARKER.len())
                .any(|w| w == ENCRYPTED_MARKER),
            "the restored file holds only ciphertext"
        );
    }

    #[test]
    fn a_plaintext_archived_base_refuses_a_database_key() {
        let (env, store, _) = setup_ha();
        let mut authority = prepared(&env, &store);
        authority.set_encryption_key(Some(crate::EncryptionKey::from_bytes([7; 32])));
        let database = env.dir.path().join("writer.vlite");
        let error = authority.prepare_database(&database).unwrap_err();
        assert!(error.starts_with("writer_authority_"), "{error}");
        assert!(!database.exists());
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn superseded_collision_refuses_before_download_and_ann_cache_is_removed_on_success() {
        let (env, store, _) = setup_ha();
        let mut authority = prepared(&env, &store);
        let database = env.dir.path().join("writer.vlite");
        let superseded = env.dir.path().join("writer.vlite.superseded-epoch1");
        std::fs::write(&database, b"old bytes").unwrap();
        std::fs::write(&superseded, b"keep forensic evidence").unwrap();
        let error = authority.prepare_database(&database).unwrap_err();
        assert!(error.starts_with("writer_authority_base_unverified:"));
        assert_eq!(std::fs::read(&database).unwrap(), b"old bytes");
        assert_eq!(
            std::fs::read(&superseded).unwrap(),
            b"keep forensic evidence"
        );
        assert_eq!(env.pins(), 0);

        let (objects, prefix) = env.sets.coordination();
        authority.store = AuthorityStore::new(objects, prefix);
        authority.prepared = None;
        std::fs::remove_file(&superseded).unwrap();
        let ann = crate::Database::ann_snapshot_path(&database);
        std::fs::write(&ann, b"stale cache").unwrap();
        authority.prepare_database(&database).unwrap();
        assert!(!ann.exists());
    }

    /// Linux: an SMB/CIFS database directory cannot enforce the no-replace
    /// install, so the restore is refused before the database is moved.
    #[cfg(target_os = "linux")]
    #[test]
    fn smb_database_directory_refuses_restore_before_moving_the_database() {
        use crate::server::cloud_recovery::{
            CIFS_SUPER_MAGIC, clear_simulated_file_system, simulate_file_system,
        };
        for existing in [false, true] {
            let (env, store, _) = setup_ha();
            let mut authority = prepared(&env, &store);
            let database = env.dir.path().join("writer.vlite");
            if existing {
                std::fs::write(&database, b"old bytes").unwrap();
            }
            let entries = || {
                let mut names: Vec<_> = std::fs::read_dir(env.dir.path())
                    .unwrap()
                    .map(|e| e.unwrap().file_name())
                    .collect();
                names.sort();
                names
            };
            let before = entries();
            simulate_file_system(|_| Some(Ok(CIFS_SUPER_MAGIC)));
            let error = authority.prepare_database(&database).unwrap_err();
            clear_simulated_file_system();
            // No staging, superseded or other entry is left behind.
            assert_eq!(entries(), before, "{error}");
            assert!(
                error.starts_with("writer_authority_unavailable:"),
                "{error}"
            );
            assert!(error.contains("SMB"), "{error}");
            if existing {
                assert_eq!(std::fs::read(&database).unwrap(), b"old bytes");
            } else {
                assert!(!database.exists());
            }
            assert_eq!(env.pins(), 0);
        }
    }

    /// ITEM-010: an authority bound to a lineage (for example a journaled
    /// seed's, before its install) is never answered by creating a database:
    /// startup refuses before `--create-if-missing` could occupy the path.
    #[test]
    fn startup_never_creates_a_database_for_an_existing_authority() {
        let entries = |dir: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        for claimed in [false, true] {
            let env = crate::server::cloud_recovery::tests::setup();
            let (objects, prefix) = env.sets.coordination();
            let store = AuthorityStore::new(objects.clone(), prefix.clone());
            let lineage = crate::maintenance::inspect_detail(env.dir.path().join("source.vlite"))
                .unwrap()
                .lineage
                .map(|lineage| format!("{lineage:016x}"))
                .unwrap();
            let created = store.create("installation", "scope", &lineage).unwrap();
            if claimed {
                store.claim(&created, 1).unwrap();
            }
            let authority = || WriterAuthority {
                store: AuthorityStore::new(objects.clone(), prefix.clone()),
                sets: env.sets.clone(),
                target: serde_json::from_slice(
                    &std::fs::read(env.dir.path().join("target.json")).unwrap(),
                )
                .unwrap(),
                prepared: None,
                policy: None,
                image: None,
                memory_bindings: false,
                binding: None,
                capacity_file: None,
                encryption_key: None,
            };
            let before = store.read().unwrap().record;
            let files = entries(env.dir.path());
            let database = env.dir.path().join("writer.vlite");
            let error = authority().prepare_database(&database).unwrap_err();
            assert!(
                error.starts_with("writer_authority_lineage_mismatch:"),
                "{error}"
            );
            assert!(!database.exists());
            assert_eq!(entries(env.dir.path()), files);
            assert_eq!(store.read().unwrap().record, before);
            if !claimed {
                // The authority's own database is still prepared and claimed.
                std::fs::copy(env.dir.path().join("source.vlite"), &database).unwrap();
                let mut startup = authority();
                assert!(startup.prepare_database(&database).unwrap().is_none());
                assert_eq!(
                    enroll(&database, startup).unwrap().writer_fence.epoch(),
                    Some(1)
                );
            }
        }
    }

    #[test]
    fn base_without_restore_is_not_claimed() {
        let (env, store, _) = setup_ha();
        let authority = prepared(&env, &store);
        let database = env.dir.path().join("source.vlite");
        let error = enroll(&database, authority).err().unwrap();
        assert!(
            error.starts_with("writer_authority_base_unverified:"),
            "{error}"
        );
    }

    #[test]
    fn opened_database_must_still_match_the_restore_evidence() {
        for change_lineage in [false, true] {
            let (env, store, _) = setup_ha();
            let mut authority = prepared(&env, &store);
            let database = env.dir.path().join("writer.vlite");
            authority.prepare_database(&database).unwrap();
            if change_lineage {
                std::fs::remove_file(&database).unwrap();
                crate::Database::create_with_format(&database, 3, crate::FormatVersion::V4)
                    .unwrap()
                    .close()
                    .unwrap();
            } else {
                let mut db = crate::Database::open(&database).unwrap();
                db.put(99, &[1.0, 2.0, 3.0], b"changed after restore")
                    .unwrap();
                db.close().unwrap();
            }
            let error = enroll(&database, authority).err().unwrap();
            assert!(
                error.starts_with("writer_authority_base_mismatch:"),
                "{error}"
            );
            assert!(store.read().unwrap().record.writer_id.is_none());
        }
    }

    #[test]
    fn claim_cas_conflict_does_not_retry() {
        let (memory, store) = setup();
        let rival = AuthorityStore::new(memory.clone(), "test/".into());
        memory.hook(Op::Put, KEY, move || {
            rival.claim(&rival.read().unwrap(), 1).unwrap();
        });
        refusal(store, Some(LINEAGE), "writer_authority_conflict");
    }

    /// ITEM-007: a claim that passed `check_write_enable` before a hold and
    /// is still in flight must not land after it.
    #[test]
    fn a_hold_defeats_an_in_flight_startup_claim() {
        use crate::server::tenant_provisioning::guard::{
            Guards,
            tests::{OPERATION, TENANT},
        };
        let (memory, store) = setup();
        let holder = Guards::new(memory.clone(), "test/");
        memory.hook(Op::Put, KEY, move || {
            holder.hold(TENANT, OPERATION).unwrap();
        });
        refusal(store, Some(LINEAGE), "writer_authority_conflict");
        let record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
        assert!(record.writer_id.is_none(), "nothing claimed");
        // Once the holder enables writes, a fresh startup claims.
        let guards = Guards::new(memory.clone(), "test/");
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        refusal(store, Some(LINEAGE), "lifecycle_write_disabled");
        guards.enable_writes(TENANT, OPERATION).unwrap();
        let store = AuthorityStore::new(memory, "test/".into());
        assert_eq!(claim(store, Some(LINEAGE)).unwrap().epoch(), Some(1));
    }

    #[test]
    fn unknown_claim_is_read_back_or_refused_as_unresolved() {
        let (memory, store) = setup();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        assert!(claim(store, Some(LINEAGE)).unwrap().ready());
        let (memory, store) = setup();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        memory.fault(Op::Get, KEY, Fault::Refuse, 1, 1);
        refusal(store, Some(LINEAGE), "writer_authority_unresolved");
    }

    #[tokio::test]
    async fn periodic_recheck_recovers_then_fences_an_idle_writer() {
        let (memory, store) = setup();
        let fence = claim(store, Some(LINEAGE)).unwrap();
        let mut authority_stop = fence.stop_signal().unwrap();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        assert!(fence.verify_before_commit().is_err());
        assert_eq!(fence.state(), State::AuthorityUnavailable);
        let task = tokio::spawn(recheck(fence.clone(), Duration::from_millis(5), stop_rx));
        tokio::time::timeout(Duration::from_secs(2), async {
            while fence.state() != State::Serving {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let store = AuthorityStore::new(memory, "test/".into());
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), authority_stop.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(*authority_stop.borrow());
        assert_eq!(fence.state(), State::Fenced);
        assert_eq!(fence.exit_code(), Some(1));
        task.await.unwrap().unwrap();
        drop(stop_tx);
    }

    #[tokio::test]
    async fn disabled_recheck_does_no_store_operation() {
        let (memory, _) = setup();
        memory.hook(Op::Get, KEY, || panic!("disabled authority must not read"));
        let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        recheck(WriterFence::disabled(), Duration::from_millis(1), stop_rx)
            .await
            .unwrap();
    }

    /// S7 hook item 4: every recheck first passes the monitor's park point,
    /// on the blocking pool, so a parked monitor delays the authority check
    /// itself. A failed park point must not leave the writer unrechecked
    /// (decision 5, S2d ruling). It fences the writer through the detected-
    /// loss path (writes 503 `writer_authority_unavailable`, stop signalled),
    /// then journals `ha_control_failed`, and only then ends the monitor
    /// with its error.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_monitor_park_point_precedes_each_recheck_and_its_failure_fences_the_writer() {
        use crate::server::logs;
        use std::sync::{Mutex, mpsc};
        let (memory, store) = setup();
        let fence = claim(store, Some(LINEAGE)).unwrap();
        let since = logs::buffer().snapshot().3;
        let (entered_tx, entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<Result<(), String>>();
        let released = Mutex::new(released);
        let park = move || {
            entered_tx.send(()).unwrap();
            released.lock().unwrap().recv().unwrap()
        };
        let (read_tx, read) = mpsc::channel();
        memory.hook(Op::Get, KEY, move || read_tx.send(()).unwrap());
        let (_stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(recheck_parked(
            fence.clone(),
            Duration::from_millis(1),
            stop_rx,
            park,
            None,
        ));
        let wait = Duration::from_secs(10);
        tokio::task::spawn_blocking(move || {
            entered
                .recv_timeout(wait)
                .expect("the monitor reached its park point");
            assert!(
                read.recv_timeout(Duration::from_millis(200)).is_err(),
                "no authority check while the monitor is parked"
            );
            release.send(Ok(())).unwrap();
            read.recv_timeout(wait)
                .expect("the check follows the park point");
            entered
                .recv_timeout(wait)
                .expect("the next recheck parks again");
            release
                .send(Err(
                    "ha_control_failed: timeout: control gate deadline expired".into(),
                ))
                .unwrap();
        })
        .await
        .unwrap();
        let error = tokio::time::timeout(wait, task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(error.starts_with("ha_control_failed: timeout"), "{error}");
        assert_eq!(fence.state(), State::Fenced);
        assert_eq!(fence.exit_code(), Some(1), "the detected-loss stop path");
        let refused = fence.admit_mutation().unwrap_err();
        assert_eq!(
            (refused.status, refused.code),
            (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable"
            )
        );
        let prefix: String = fence
            .authority()
            .unwrap()
            .1
            .writer_id
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(8)
            .collect();
        let logged: Vec<_> = logs::buffer()
            .snapshot()
            .0
            .into_iter()
            .filter(|entry| entry.seq > since && entry.fields["writer_prefix"] == prefix.as_str())
            .collect();
        let only = |event: &str| {
            let lines: Vec<_> = logged
                .iter()
                .filter(|entry| entry.fields["event"] == event)
                .collect();
            assert_eq!(lines.len(), 1, "one {event} line of this writer");
            lines[0]
        };
        let journaled = only("ha_control_failed");
        assert_eq!(journaled.fields["task"], "monitor");
        assert_eq!(journaled.fields["error"], error.as_str());
        assert!(
            only("writer_fenced").seq < journaled.seq,
            "fenced before the journal line"
        );
    }
}
