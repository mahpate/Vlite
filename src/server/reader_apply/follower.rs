use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, Clock, Database, PinnedSet, Progress, Service, log_stderr};
use crate::server::{
    authority::{HeadRef, MaintenanceState, Observed, Phase, SealedCut},
    cloud_backup::{
        self as cloud, HaIdentity, Manifest, PinKind, Record, SetState, Sets, archive::Follow,
    },
    cloud_recovery,
    serve_mode::unix_ms,
};

#[path = "strict.rs"]
mod strict;
pub use strict::{EnrollmentHead, EnrollmentTarget};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReaderApplyConfig {
    pub target_file: PathBuf,
    pub shared_key_file: Option<PathBuf>,
    pub follower_dir: PathBuf,
    pub capacity_bytes: u64,
    pub staleness_bound_ms: u64,
    pub poll_interval_ms: u64,
    /// Pin sets with reader pin objects instead of set record writes, so the
    /// reader needs no write to records or authority (design-tenant-
    /// provisioning ITEM-008). Enable only once every writer and janitor on
    /// the prefix honours reader pin objects.
    #[serde(default)]
    pub isolated_pins: bool,
    /// Absent only for legacy profiles. Trusted materialization must prevent
    /// omission/downgrade in the strict DD-009 profile.
    #[serde(default)]
    pub enrollment_target: Option<EnrollmentTarget>,
    /// The database key, never read from the configuration file: the server
    /// supplies it from its own key custody. Required for an encrypted HA
    /// set and refused for an unencrypted one.
    #[serde(skip)]
    pub encryption_key: Option<crate::EncryptionKey>,
}

/// The same lock, replay checks, incomplete-tail refusal and CRC as full
/// verification, without holding an encrypted copy's payloads before the
/// separate full open (ITEM-010).
fn verify_copy(
    path: &Path,
    key: Option<&crate::EncryptionKey>,
) -> Result<crate::maintenance::Verification, ApiError> {
    crate::maintenance::verify_summary(path, key)
        .map(|(verification, _)| verification)
        .map_err(|e| error("reader_apply_verify_failed", e.to_string()))
}

fn open_copy(path: &Path, key: Option<&crate::EncryptionKey>) -> Result<Database, ApiError> {
    match key {
        Some(key) => Database::open_read_only_encrypted(path, key),
        None => Database::open_read_only(path),
    }
    .map_err(|e| error("reader_apply_open_failed", e.to_string()))
}

fn invalid(detail: &str) -> String {
    format!("reader_apply_invalid: {detail}")
}

impl ReaderApplyConfig {
    pub fn load(file: &Path, served: &Path) -> Result<Self, String> {
        let mut file = fs::File::open(file).map_err(|_| invalid("cannot read configuration"))?;
        let too_large = |file: &fs::File| {
            file.metadata()
                .map(|metadata| metadata.len() > 65_536)
                .map_err(|_| invalid("cannot inspect configuration"))
        };
        if too_large(&file)? {
            return Err(invalid("configuration exceeds 64 KiB"));
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take(65_536)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("cannot read configuration"))?;
        if too_large(&file)? {
            return Err(invalid("configuration exceeds 64 KiB"));
        }
        let config: Self = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("configuration fields are invalid"))?;
        config.validate(served)?;
        Ok(config)
    }

    fn validate(&self, served: &Path) -> Result<(), String> {
        let config = self;
        if !config.follower_dir.is_absolute()
            || config
                .follower_dir
                .components()
                .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
            || config
                .follower_dir
                .to_string_lossy()
                .split(std::path::is_separator)
                .any(|c| c == "." || c == "..")
        {
            return Err(invalid(
                "follower_dir must be absolute without dot components",
            ));
        }
        if !(1..=cloud::MAX_DATABASE_BYTES).contains(&config.capacity_bytes) {
            return Err(invalid("capacity_bytes must be between 1 and 1073741824"));
        }
        if !(1..=3_600_000).contains(&config.staleness_bound_ms) {
            return Err(invalid("staleness_bound_ms must be between 1 and 3600000"));
        }
        if config.poll_interval_ms == 0 || config.poll_interval_ms >= config.staleness_bound_ms {
            return Err(invalid(
                "poll_interval_ms must be positive and below the staleness bound",
            ));
        }
        if served.as_os_str()
            != config
                .follower_dir
                .join("reader-a")
                .join("database.vlite")
                .as_os_str()
        {
            return Err(invalid("served path must be slot A"));
        }
        if let Some(target) = &config.enrollment_target {
            target.validate(&config.target_file).map_err(|error| {
                invalid(if error.message == "unsupported strict enrollment target" {
                    &error.message
                } else {
                    "invalid strict enrollment target"
                })
            })?;
        }
        Ok(())
    }
}

struct State {
    served: usize,
    sealed: Option<(Box<SealedCut>, Arc<()>)>,
    released: bool,
    strict_head: Option<crate::server::authority::HeadRef>,
    record: Record,
    manifest: Manifest,
    ha: Option<HaIdentity>,
    pin: String,
    reset_standby: bool,
    retired_pins: Vec<(String, String)>,
}

struct Follower {
    sets: Sets,
    config: ReaderApplyConfig,
    pin_reason: String,
    slots: [PathBuf; 2],
    progress: Arc<Progress>,
    state: Mutex<State>,
}

pub struct ReaderApply {
    inner: Arc<Follower>,
    worker: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Confirmed,
    Swapped,
    Retry,
    Failed,
    Stopped,
}

fn error(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn io_error(error: std::io::Error) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "reader_apply_io",
        error.to_string(),
    )
}

const CLOCK_INVALID: &str = "the local monotonic clock cannot age a freshness confirmation";

fn clock_invalid() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "reader_apply_clock_invalid",
        CLOCK_INVALID,
    )
}

/// A step that cannot anchor or publish confirms nothing and is retried.
fn log_clock_invalid() {
    log_stderr(
        "warn",
        "reader_apply",
        json!({"event":"reader_apply_clock_invalid","reason":CLOCK_INVALID}).to_string(),
    );
}

fn replica(isolated: bool) -> Result<String, ApiError> {
    replica_identity(
        std::env::var("CONTAINER_APP_REPLICA_NAME").ok(),
        std::env::var("HOSTNAME").ok(),
        std::process::id(),
        isolated,
    )
}

/// The pin-owner name of this replica: the platform replica name, else
/// the host name, else `pid-<pid>`. Isolated pins release and recover by
/// this name, so there it must be a set, non-empty platform name usable
/// verbatim: a `pid-<pid>` fallback, or a name rewritten or truncated by
/// sanitizing, could equal another live replica's and release its pins.
fn replica_identity(
    container: Option<String>,
    host: Option<String>,
    pid: u32,
    isolated: bool,
) -> Result<String, ApiError> {
    let raw = container.or(host);
    let name = sanitize(raw.as_deref().unwrap_or(&format!("pid-{pid}")));
    if isolated
        && raw
            .as_deref()
            .is_none_or(|raw| raw.is_empty() || raw != name)
    {
        return Err(error(
            "reader_apply_invalid",
            "isolated reader pins need a unique platform replica name \
             (CONTAINER_APP_REPLICA_NAME or HOSTNAME) of at most 120 \
             characters from [A-Za-z0-9._-]",
        ));
    }
    Ok(name)
}

fn sanitize(raw: &str) -> String {
    raw.chars()
        .take(120)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The reason on every set pin a reader replica holds: control-owned
/// recovery (design-tenant-provisioning ITEM-013) selects a stopped
/// replica's pins by it.
pub(in crate::server) fn pin_reason(replica: &str) -> String {
    format!("reader-apply:{replica}")
}

fn slot_dirs(config: &ReaderApplyConfig) -> [PathBuf; 2] {
    [
        config.follower_dir.join("reader-a"),
        config.follower_dir.join("reader-b"),
    ]
}

fn clean_slots(dirs: &[PathBuf; 2]) {
    for dir in dirs {
        // Never follow or remove a non-directory supplied in place of a slot.
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
                if let Err(error) = fs::remove_dir_all(dir) {
                    log_stderr(
                        "error",
                        "reader_apply",
                        json!({
                            "event":"reader_apply_cleanup_failed","reason":error.to_string()
                        })
                        .to_string(),
                    );
                }
            }
            _ => {}
        }
    }
}

impl ReaderApply {
    pub fn enroll(config: ReaderApplyConfig) -> Result<Self, String> {
        let fail = |error: ApiError| format!("{}: {}", error.code, error.message);
        // Before any store access: an ambiguous pin owner touches nothing.
        let replica = replica(config.isolated_pins).map_err(fail)?;
        let sets = cloud_recovery::connect(&config.target_file, config.shared_key_file.as_deref())
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        Self::enroll_with(sets, config, &replica, unix_ms()).map_err(fail)
    }

    pub(super) fn enroll_with(
        sets: Sets,
        config: ReaderApplyConfig,
        replica: &str,
        now: u64,
    ) -> Result<Self, ApiError> {
        Self::enroll_clocked(sets, config, replica, now, Clock::system())
    }

    /// Enrolls with `clock` as the local monotonic freshness source; `now`
    /// is wall time for pins and diagnostics only.
    pub(super) fn enroll_clocked(
        sets: Sets,
        config: ReaderApplyConfig,
        replica: &str,
        now: u64,
        clock: Clock,
    ) -> Result<Self, ApiError> {
        Self::enroll_replica(
            sets,
            config,
            replica,
            std::env::var("CONTAINER_APP_REVISION").ok(),
            now,
            clock,
        )
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::server) fn enroll_for_installer(
        sets: Sets,
        config: ReaderApplyConfig,
        replica: &str,
        revision: &str,
    ) -> Result<Self, ApiError> {
        Self::enroll_replica(
            sets,
            config,
            replica,
            Some(revision.to_owned()),
            unix_ms(),
            Clock::system(),
        )
    }

    fn enroll_replica(
        sets: Sets,
        config: ReaderApplyConfig,
        replica: &str,
        revision: Option<String>,
        now: u64,
        clock: Clock,
    ) -> Result<Self, ApiError> {
        if config.enrollment_target.is_some() {
            config
                .validate(&config.follower_dir.join("reader-a").join("database.vlite"))
                .map_err(|_| {
                    error(
                        "reader_apply_invalid",
                        "invalid strict reader configuration",
                    )
                })?;
        }
        let mut progress = Progress::with_clock(clock);
        if config.isolated_pins {
            progress.serving_replica = revision
                .filter(|name| !name.is_empty())
                .map(|name| (name, replica.to_owned()));
        }
        let progress = Arc::new(progress);
        // Anchored before the authoritative read: every read, fetch, apply
        // and copy below consumes the staleness bound.
        let anchor = progress.sample().ok_or_else(clock_invalid)?;
        let authority = sets.read_authority()?;
        if config.enrollment_target.is_none()
            && authority.as_ref().is_some_and(|observed| {
                observed.record.writer_profile
                    == Some(crate::server::authority::WriterProfile::DisposableV1)
            })
        {
            return Err(error(
                "reader_enrollment_required",
                "the disposable-v1 reader profile requires a strict enrollment target",
            ));
        }
        if let Some(target) = &config.enrollment_target {
            target.authenticate(&sets, authority.as_ref(), &config.target_file)?;
        }
        let strict_record = config
            .enrollment_target
            .as_ref()
            .map(|target| target.resolve(&sets, authority.as_ref()))
            .transpose()?;
        let head = authority
            .as_ref()
            .map(|observed| {
                observed
                    .record
                    .head
                    .as_ref()
                    .or_else(|| {
                        config
                            .enrollment_target
                            .is_none()
                            .then_some(observed.record.base.as_ref())
                            .flatten()
                    })
                    .ok_or_else(|| {
                        error(
                            "reader_apply_no_set",
                            "no published backup set is available",
                        )
                    })
            })
            .transpose()?;
        let listing = if config.enrollment_target.is_none() {
            Some(sets.list()?)
        } else {
            None
        };
        let chosen = strict_record
            .as_ref()
            .or_else(|| {
                listing
                    .as_ref()?
                    .sets
                    .iter()
                    .filter_map(|set| set.record.as_ref())
                    .find(|record| {
                        record.state == SetState::Published
                            && head.is_none_or(|head| head.set_id == record.set_id)
                    })
            })
            .ok_or_else(|| {
                error(
                    "reader_apply_no_set",
                    "no published backup set is available",
                )
            })?;
        let reason = pin_reason(replica);
        let isolated = config.isolated_pins;
        if isolated {
            for (set, pin) in sets.reader_pins()? {
                if pin.reason == reason {
                    sets.release_reader(&set, &pin.id)?;
                }
            }
        } else {
            for record in listing
                .iter()
                .flat_map(|listing| &listing.sets)
                .filter_map(|set| set.record.as_ref())
                .chain(strict_record.iter())
            {
                for pin in record.pins.iter().filter(|pin| pin.reason == reason) {
                    sets.release(&record.set_id, &pin.id, now)?;
                }
            }
        }
        let pin = if isolated {
            sets.pin_reader(&chosen.set_id, &reason, now)?
        } else {
            sets.pin(&chosen.set_id, &reason, PinKind::Operation, now)?
        };
        let dirs = slot_dirs(&config);
        let enrolled = (|| {
            for dir in &dirs {
                match fs::symlink_metadata(dir) {
                    Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                    Ok(_) => {
                        return Err(error(
                            "reader_apply_invalid",
                            "a follower slot is not a real directory",
                        ));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io_error(e)),
                }
            }
            for dir in &dirs {
                if dir.exists() {
                    fs::remove_dir_all(dir).map_err(io_error)?;
                }
            }
            fs::create_dir_all(&config.follower_dir).map_err(io_error)?;
            for dir in &dirs {
                cloud::create_private_subdir(dir).map_err(io_error)?;
            }
            let key = config.encryption_key.as_ref();
            let fetched = sets.fetch_with_key(
                &chosen.set_id,
                &pin.id,
                &dirs[0],
                config.capacity_bytes,
                key,
            )?;
            let followed = match head {
                Some(head) => {
                    if fetched.ha.is_none()
                        || fetched.record.manifest_sha256 != head.manifest_sha256
                    {
                        return Err(error(
                            "reader_apply_reseed_required",
                            "the authority head does not name this HA baseline",
                        ));
                    }
                    fetched
                        .ha
                        .as_ref()
                        .expect("checked HA manifest")
                        .check_scope(
                            &fetched.manifest.installation_id,
                            &authority.as_ref().expect("head has an authority").record,
                        )?;
                    sets.follow_archive_ha_with_key(
                        &fetched.record,
                        &fetched.manifest,
                        &fetched.database,
                        head,
                        key,
                        config.capacity_bytes,
                    )?
                }
                None => sets.follow_archive(
                    &fetched.record,
                    &fetched.manifest,
                    &fetched.database,
                    config.capacity_bytes,
                )?,
            };
            let sequence = match followed {
                Follow::Applied { sequence, .. } | Follow::Current { sequence } => sequence,
                Follow::Reseed(reason) => {
                    return Err(error("reader_apply_reseed_required", reason));
                }
            };
            let len = fs::metadata(&fetched.database).map_err(io_error)?.len();
            if len > config.capacity_bytes {
                return Err(error(
                    "reader_capacity_exceeded",
                    "the follower exceeds its capacity ceiling",
                ));
            }
            cloud::check_restore_space(
                cloud::free_bytes(&config.follower_dir),
                len.saturating_add(cloud::RESTORE_SPACE_MARGIN),
            )?;
            let mut input = fs::File::open(&fetched.database).map_err(io_error)?;
            let mut output =
                cloud::create_private_file(&dirs[1].join("database.vlite")).map_err(io_error)?;
            std::io::copy(&mut input, &mut output).map_err(io_error)?;
            output.sync_all().map_err(io_error)?;
            drop(output);
            if let Some(target) = &config.enrollment_target {
                for dir in &dirs {
                    let path = dir.join("database.vlite");
                    let verification = verify_copy(&path, key)?;
                    if verification.inspection.commits != sequence
                        || verification.inspection.incomplete_tail_bytes != 0
                    {
                        return Err(error(
                            "reader_apply_verify_failed",
                            "strict served copy differs from selected head",
                        ));
                    }
                    let database = open_copy(&path, key)?;
                    let matches = database.lineage().map(cloud::lineage_hex).as_deref()
                        == Some(target.lineage.as_str());
                    database
                        .close()
                        .map_err(|e| error("reader_apply_open_failed", e.to_string()))?;
                    if !matches {
                        return Err(error(
                            "reader_apply_verify_failed",
                            "strict served copy lineage differs",
                        ));
                    }
                }
                target.validate(&config.target_file)?;
                target.recheck(&sets, head.expect("strict head validated"))?;
            }
            Ok((fetched, sequence))
        })();
        let (fetched, sequence) = match enrolled {
            Ok(value) => value,
            Err(error) => {
                clean_slots(&dirs);
                release(&sets, isolated, &chosen.set_id, &pin.id, now);
                return Err(error);
            }
        };
        progress.set_bound(config.staleness_bound_ms);
        // Only an HA follower, whose authority scope is checked, stamps.
        let epoch = head.filter(|_| fetched.ha.is_some()).map(|head| head.epoch);
        // A recovering authority's frozen base is served at its verified
        // position and epoch, but it confirms no freshness: a replacement
        // reader stays stale until a serving head confirms it.
        let recovering = authority.as_ref().is_some_and(|observed| {
            observed.record.phase == crate::server::authority::Phase::Recovering
        });
        let pinned = PinnedSet::new(&chosen.set_id, &pin.id);
        if recovering {
            progress.record_unconfirmed(sequence, epoch, pinned);
        } else if !progress.publish_generation(sequence, epoch, anchor, now, Some(pinned)) {
            clean_slots(&dirs);
            release(&sets, isolated, &chosen.set_id, &pin.id, now);
            return Err(clock_invalid());
        }
        if config.enrollment_target.is_some() && progress.freshness(progress.observation()).stale {
            clean_slots(&dirs);
            release(&sets, isolated, &chosen.set_id, &pin.id, now);
            return Err(error(
                "reader_apply_stale",
                "strict enrollment consumed its freshness bound",
            ));
        }
        let mut event = json!({
            "event":"reader_apply_enrolled","set_id":chosen.set_id,
            "sequence":sequence,"pin_id":pin.id
        });
        if let Some(target) = &config.enrollment_target {
            event["epoch"] = json!(target.epoch);
            event["startup_attempt_nonce"] = json!(&target.startup_attempt_nonce[..8]);
        }
        log_stderr("info", "reader_apply", event.to_string());
        let strict_head = config.enrollment_target.as_ref().and(head).cloned();
        Ok(Self {
            inner: Arc::new(Follower {
                sets,
                config,
                pin_reason: reason,
                slots: dirs.map(|dir| dir.join("database.vlite")),
                progress,
                state: Mutex::new(State {
                    served: 0,
                    sealed: None,
                    released: false,
                    strict_head,
                    record: fetched.record,
                    manifest: fetched.manifest,
                    ha: authority.and(fetched.ha),
                    pin: pin.id,
                    reset_standby: false,
                    retired_pins: Vec::new(),
                }),
            }),
            worker: None,
        })
    }

    pub(in crate::server::reader_apply) fn progress(&self) -> Arc<Progress> {
        self.inner.progress.clone()
    }

    pub(super) fn binding_generation(&self) -> Option<u64> {
        self.inner
            .config
            .enrollment_target
            .as_ref()
            .map(|target| target.memory_binding_generation)
    }

    pub fn step(&self, service: &Service, now: u64) -> Step {
        self.inner.step(service, now)
    }

    pub fn start(&mut self, service: Service) {
        if self.worker.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let inner = self.inner.clone();
        match thread::Builder::new()
            .name("vlite-reader-apply".into())
            .spawn(move || {
                while matches!(
                    rx.recv_timeout(Duration::from_millis(inner.config.poll_interval_ms)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    if inner.step(&service, unix_ms()) == Step::Stopped {
                        break;
                    }
                }
            }) {
            Ok(worker) => self.worker = Some((tx, worker)),
            Err(error) => {
                self.inner
                    .progress
                    .fail(format!("cannot start reader apply thread: {error}"));
                self.inner.release(unix_ms());
            }
        }
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some((tx, worker)) = self.worker.take() {
            let _ = tx.send(());
            if worker.join().is_err() {
                self.inner
                    .progress
                    .fail("reader apply thread panicked".into());
            }
        }
        self.inner.release(unix_ms());
    }
}

impl Drop for ReaderApply {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn release(sets: &Sets, isolated: bool, set: &str, pin: &str, now: u64) -> bool {
    let released = if isolated {
        sets.release_reader(set, pin)
    } else {
        sets.release(set, pin, now)
    };
    match released {
        Ok(_) => {
            log_stderr(
                "info",
                "reader_apply",
                json!({
                    "event":"reader_apply_pin_released","set_id":set,"pin_id":pin
                })
                .to_string(),
            );
            true
        }
        Err(error) => {
            log_stderr(
                "error",
                "reader_apply",
                json!({
                    "event":"reader_apply_pin_release_failed","code":error.code
                })
                .to_string(),
            );
            false
        }
    }
}

impl Follower {
    fn check_strict_pin(
        &self,
        baseline: &Record,
        head: &HeadRef,
        pin: &str,
    ) -> Result<(), ApiError> {
        if self.config.enrollment_target.is_none() || !self.config.isolated_pins {
            return Ok(());
        }
        let refused = || {
            error(
                "reader_apply_reseed_required",
                "the strict followed baseline or isolated reader pin is no longer retained",
            )
        };
        let retained = self.sets.pinned_record(&head.set_id, pin)?;
        if retained.set_id != baseline.set_id
            || retained.installation_id != baseline.installation_id
            || retained.manifest_sha256 != baseline.manifest_sha256
            || retained.manifest_sha256 != head.manifest_sha256
        {
            return Err(refused());
        }
        // pinned_record accepts legacy record pins too. An equal ID must
        // not stand in for this follower's live isolated pin object.
        if retained.pins.iter().any(|legacy| legacy.id == pin) {
            let (store, prefix) = self.sets.coordination();
            let blob = store
                .get(
                    &format!("{prefix}reader-pins/{}/{pin}.json", head.set_id),
                    1024 * 1024,
                )
                .map_err(ApiError::from)?;
            let isolated: cloud::Pin =
                serde_json::from_slice(&blob.bytes).map_err(|_| refused())?;
            if isolated.id != pin
                || isolated.kind != PinKind::Operation
                || isolated.reason != self.pin_reason
            {
                return Err(refused());
            }
        }
        Ok(())
    }

    /// A seal confirms one immutable selection, not just an equal sequence.
    /// The first poll exchanges a freshly restored generation even if a
    /// previous set happened to contain the very same ciphertext.
    fn confirm_sealed(
        &self,
        service: &Service,
        state: &mut State,
        authority: &Observed,
        cut: &SealedCut,
        anchor: Duration,
        now: u64,
    ) -> Result<Step, ApiError> {
        let Some((selected, generation)) = &state.sealed else {
            return self.rollover(service, state, authority, anchor, now);
        };
        let head = &cut.head;
        if selected.as_ref() != cut {
            // A poll can miss the intervening Serving phase. Only a later
            // writer epoch can select a different seal; it must restore anew.
            if head.epoch <= selected.head.epoch {
                return Ok(Step::Retry);
            }
            return self.rollover(service, state, authority, anchor, now);
        }
        if state.record.set_id != head.set_id {
            return Ok(Step::Retry);
        }
        let archive = self.sets.open_archive_ha_at(head)?;
        if archive.manifest.manifest != state.manifest
            || Some(&archive.manifest.authority) != state.ha.as_ref()
            || self
                .sets
                .pinned_record(&head.set_id, &state.pin)?
                .manifest_sha256
                != head.manifest_sha256
            || self.sets.read_authority()?.as_ref() != Some(authority)
        {
            return Ok(Step::Retry);
        }
        let owner = service
            .database
            .read()
            .map_err(|_| error("reader_apply_verify_failed", "reader owner failed"))?;
        let Some(db) = owner.as_ref() else {
            return Ok(Step::Retry);
        };
        if !db
            .reader_cut
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, generation))
            || !matches_cut(db, cut)
            || !self
                .progress
                .publish(head.sequence, Some(head.epoch), anchor, now)
        {
            return Ok(Step::Retry);
        }
        Ok(Step::Confirmed)
    }

    /// Only the unserved slot is disposable. Keep the old baseline and pin
    /// until the new copy is verified against the same authority observation.
    fn rollover(
        &self,
        service: &Service,
        state: &mut State,
        authority: &crate::server::authority::Observed,
        anchor: Duration,
        now: u64,
    ) -> Result<Step, ApiError> {
        let refused = || {
            error(
                "reader_apply_reseed_required",
                "rollover requires an authoritative nonregressing full baseline",
            )
        };
        let cut = authority
            .record
            .sealed_cut()
            .filter(|_| authority.record.phase == Phase::Recovering);
        let (head, writer_id) = match cut {
            Some(cut)
                if self.config.enrollment_target.is_none()
                    && self.config.encryption_key.is_some() =>
            {
                (&cut.head, &cut.writer_id)
            }
            _ if authority.record.phase == Phase::Serving => (
                authority.record.head.as_ref().ok_or_else(refused)?,
                authority.record.writer_id.as_ref().ok_or_else(refused)?,
            ),
            _ => return Err(refused()),
        };
        let identity = state.ha.as_ref().ok_or_else(refused)?;
        identity.check_scope(&state.manifest.installation_id, &authority.record)?;
        if head.epoch < identity.epoch
            || (head.epoch == identity.epoch && writer_id != &identity.writer_id)
            || head.sequence < self.progress.applied().0
        {
            return Err(refused());
        }
        if let Some(target) = &self.config.enrollment_target {
            target.resolve(&self.sets, Some(authority))?;
        }
        let selected_identity = HaIdentity {
            writer_id: writer_id.clone(),
            epoch: head.epoch,
            scope_id: identity.scope_id.clone(),
            lineage: identity.lineage.clone(),
        };
        // A successor's full file must cover both the served high-water mark
        // and the predecessor head fenced into its authority base.
        let baseline_floor = if selected_identity.epoch > identity.epoch {
            self.progress.applied().0.max(
                authority
                    .record
                    .base
                    .as_ref()
                    .map_or(0, |base| base.sequence),
            )
        } else {
            self.progress.applied().0
        };
        let pin = if self.config.isolated_pins {
            self.sets.pin_reader(&head.set_id, &self.pin_reason, now)?
        } else {
            self.sets
                .pin(&head.set_id, &self.pin_reason, PinKind::Operation, now)?
        };
        let standby = 1 - state.served;
        // A failed fetch may leave an incomplete standby. The next ordinary
        // follow must restore it from the intact served generation first.
        state.reset_standby = true;
        let prepared = (|| {
            let dir = self.slots[standby].parent().expect("slot directory");
            let meta = fs::symlink_metadata(dir).map_err(io_error)?;
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(error(
                    "reader_apply_invalid",
                    "a follower slot is not a real directory",
                ));
            }
            fs::remove_dir_all(dir).map_err(io_error)?;
            cloud::create_private_subdir(dir).map_err(io_error)?;
            let key = self.config.encryption_key.as_ref();
            let fetched = self.sets.fetch_with_key(
                &head.set_id,
                &pin.id,
                dir,
                self.config.capacity_bytes,
                key,
            )?;
            let ha = fetched.ha.as_ref().ok_or_else(refused)?;
            if fetched.record.manifest_sha256 != head.manifest_sha256
                || fetched.manifest.installation_id != state.manifest.installation_id
                || ha != &selected_identity
                || fetched.manifest.source_lineage != state.manifest.source_lineage
                || fetched.manifest.database.commits < baseline_floor
            {
                return Err(refused());
            }
            let (sequence, verification) = if cut.is_some() {
                // A seal names a full image. The keyed fetch verified it; do not
                // open a writable follower to replay an empty checkpoint list.
                // matches_cut below hashes the actual read-only handle.
                let archive = self.sets.open_archive_ha_at(head)?;
                if head.index_sha256.is_some()
                    || archive.manifest.manifest != fetched.manifest
                    || &archive.manifest.authority != ha
                {
                    return Err(refused());
                }
                (head.sequence, fetched.verification.clone())
            } else {
                let followed = self.sets.follow_archive_ha_with_key(
                    &fetched.record,
                    &fetched.manifest,
                    &fetched.database,
                    head,
                    key,
                    self.config.capacity_bytes,
                )?;
                let sequence = match followed {
                    Follow::Applied { sequence, .. } | Follow::Current { sequence } => sequence,
                    Follow::Reseed(reason) => {
                        return Err(error("reader_apply_reseed_required", reason));
                    }
                };
                (sequence, verify_copy(&fetched.database, key)?)
            };
            if sequence != head.sequence
                || verification.inspection.commits != sequence
                || verification.inspection.incomplete_tail_bytes != 0
            {
                return Err(error(
                    "reader_apply_verify_failed",
                    "rollover copy differs from selected head",
                ));
            }
            if verification.bytes > self.config.capacity_bytes {
                return Err(error(
                    "reader_capacity_exceeded",
                    "the follower exceeds its capacity ceiling",
                ));
            }
            let mut next = open_copy(&fetched.database, key)?;
            if next.lineage().map(cloud::lineage_hex).as_ref() != Some(&identity.lineage) {
                return Err(refused());
            }
            let sealed = if let Some(cut) = cut {
                if !matches_cut(&next, cut)
                    || self
                        .sets
                        .pinned_record(&head.set_id, &pin.id)?
                        .manifest_sha256
                        != head.manifest_sha256
                {
                    return Err(refused());
                }
                let generation = Arc::new(());
                next.reader_cut = Some(generation.clone());
                Some((Box::new(cut.clone()), generation))
            } else {
                None
            };
            if let Some(target) = &self.config.enrollment_target {
                target.validate(&self.config.target_file)?;
            }
            let current = self.sets.read_authority()?.ok_or_else(refused)?;
            if &current != authority
                && !(cut.is_some()
                    && sealed_handoff_became_ready(authority, &current)
                    && self
                        .sets
                        .pinned_record(&head.set_id, &pin.id)?
                        .manifest_sha256
                        == head.manifest_sha256
                    && self.sets.read_authority()?.as_ref() == Some(&current))
            {
                return Err(error(
                    "reader_apply_authority_moved",
                    "authority moved during rollover preparation",
                ));
            }
            self.check_strict_pin(&fetched.record, head, &pin.id)?;
            let pinned = Some(PinnedSet::new(&head.set_id, &pin.id));
            service
                .swap_reader_generation_with(next, || {
                    if !self.progress.publish_generation(
                        sequence,
                        Some(head.epoch),
                        anchor,
                        now,
                        pinned,
                    ) {
                        // The previous generation's anchor cannot confirm this pin.
                        self.progress
                            .set_position(sequence, Some(head.epoch), true, pinned);
                        log_clock_invalid();
                    }
                })
                .map_err(|e| error("reader_apply_swap_failed", e.to_string()))?;
            Ok((fetched, sequence, sealed))
        })();
        let (fetched, sequence, sealed) = match prepared {
            Ok(value) => value,
            Err(error) => {
                if !release(
                    &self.sets,
                    self.config.isolated_pins,
                    &head.set_id,
                    &pin.id,
                    now,
                ) {
                    state.retired_pins.push((head.set_id.clone(), pin.id));
                }
                return Err(error);
            }
        };
        let old_set = std::mem::replace(&mut state.record, fetched.record).set_id;
        let old_pin = std::mem::replace(&mut state.pin, pin.id);
        state.manifest = fetched.manifest;
        state.ha = fetched.ha;
        state.served = standby;
        state.sealed = sealed;
        state.strict_head = self.config.enrollment_target.as_ref().map(|_| head.clone());
        if !release(
            &self.sets,
            self.config.isolated_pins,
            &old_set,
            &old_pin,
            now,
        ) {
            state.retired_pins.push((old_set, old_pin));
        }
        log_stderr(
            "info",
            "reader_apply",
            json!({
                "event":"reader_apply_rollover","set_id":head.set_id,"sequence":sequence
            })
            .to_string(),
        );
        Ok(Step::Swapped)
    }

    fn release(&self, now: u64) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.release_retired(&mut state, now);
        if !state.released {
            state.released = release(
                &self.sets,
                self.config.isolated_pins,
                &state.record.set_id,
                &state.pin,
                now,
            );
        }
    }

    fn release_retired(&self, state: &mut State, now: u64) {
        state
            .retired_pins
            .retain(|(set, pin)| !release(&self.sets, self.config.isolated_pins, set, pin, now));
    }

    fn step(&self, service: &Service, now: u64) -> Step {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if self.progress.failure().is_some() || state.released {
            return Step::Stopped;
        }
        self.release_retired(&mut state, now);
        // Anchored before the authoritative read: the reads, apply and swap
        // of this step consume the staleness bound.
        let Some(anchor) = self.progress.sample() else {
            log_clock_invalid();
            return Step::Retry;
        };
        let result = (|| {
            let authority = self.sets.read_authority()?;
            if let Some(observed) = &authority
                && observed.record.phase == Phase::Recovering
                && let Some(cut) = observed.record.sealed_cut()
                && self.config.enrollment_target.is_none()
                && self.config.encryption_key.is_some()
            {
                return match self.confirm_sealed(service, &mut state, observed, cut, anchor, now) {
                    Ok(step) => Ok(step),
                    Err(e) => {
                        log_stderr(
                            "warn",
                            "reader_apply",
                            json!({
                                "event":"reader_apply_seal_refused", "code":e.code
                            })
                            .to_string(),
                        );
                        Ok(Step::Retry)
                    }
                };
            }
            state.sealed = None;
            if authority
                .as_ref()
                .and_then(|a| a.record.head.as_ref().or(a.record.base.as_ref()))
                .is_some_and(|head| head.set_id != state.record.set_id)
            {
                return match self.rollover(
                    service,
                    &mut state,
                    authority.as_ref().expect("checked authority"),
                    anchor,
                    now,
                ) {
                    Ok(step) => Ok(step),
                    Err(error) => {
                        log_stderr(
                            "warn",
                            "reader_apply",
                            json!({
                                "event":"reader_apply_rollover_refused",
                                "code":error.code,"reason":error.message
                            })
                            .to_string(),
                        );
                        Ok(Step::Retry)
                    }
                };
            }
            if let Some(target) = &self.config.enrollment_target {
                if authority.as_ref().is_some_and(|observed| {
                    observed.record.phase == crate::server::authority::Phase::Recovering
                }) {
                    return Ok(Step::Retry);
                }
                target.resolve(&self.sets, authority.as_ref())?;
                if let Some(previous) = &state.strict_head {
                    EnrollmentTarget::check_extension(
                        &self.sets,
                        target.serving(authority.as_ref())?,
                        previous,
                    )?;
                }
            }
            if state.ha.is_some() && authority.is_none() {
                return Err(crate::server::authority::AuthorityError::Missing.into());
            }
            let head = authority
                .as_ref()
                .map(|observed| {
                    observed
                        .record
                        .head
                        .as_ref()
                        .or_else(|| {
                            self.config
                                .enrollment_target
                                .is_none()
                                .then_some(observed.record.base.as_ref())
                                .flatten()
                        })
                        .ok_or_else(|| {
                            error(
                                "reader_apply_no_set",
                                "no published backup set is available",
                            )
                        })
                })
                .transpose()?;
            if let Some(head) = head {
                if head.set_id != state.record.set_id {
                    return Err(error(
                        "reader_apply_reseed_required",
                        "a newer published set needs a re-seed",
                    ));
                }
                if head.sequence < self.progress.applied().0 {
                    return Err(error(
                        "reader_apply_reseed_required",
                        "the archive head moved backwards",
                    ));
                }
                if let Some(identity) = &state.ha {
                    identity.check_scope(
                        &state.manifest.installation_id,
                        &authority.as_ref().expect("head has an authority").record,
                    )?;
                }
            } else {
                let listing = self.sets.list()?;
                let newest = listing
                    .sets
                    .iter()
                    .filter_map(|set| set.record.as_ref())
                    .find(|record| record.state == SetState::Published);
                if newest.is_some_and(|record| {
                    (record.created_unix_ms, &record.set_id)
                        > (state.record.created_unix_ms, &state.record.set_id)
                }) {
                    return Err(error(
                        "reader_apply_reseed_required",
                        "a newer published set needs a re-seed",
                    ));
                }
                if !listing
                    .sets
                    .iter()
                    .filter_map(|set| set.record.as_ref())
                    .any(|record| {
                        record.set_id == state.record.set_id && record.state == SetState::Published
                    })
                {
                    return Err(error(
                        "reader_apply_reseed_required",
                        "the followed set is missing or no longer published",
                    ));
                }
            }
            // Only an HA follower stamps. While the authority recovers, the
            // head is its base, whose epoch is below the record's, so a
            // gateway that already names the new epoch refuses the stamp.
            let epoch = state.ha.as_ref().and(head).map(|head| head.epoch);
            let standby = 1 - state.served;
            if state.reset_standby {
                let dir = self.slots[standby].parent().expect("slot directory");
                match fs::symlink_metadata(dir) {
                    Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                    Ok(_) => {
                        return Err(error(
                            "reader_apply_invalid",
                            "a follower slot is not a real directory",
                        ));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        cloud::create_private_subdir(dir).map_err(io_error)?;
                    }
                    Err(error) => return Err(io_error(error)),
                }
                // Reclaim the disposable standby copy before measuring: a
                // volume that holds both copies and the margin but not a
                // third copy would otherwise refuse the reset on every
                // retry. Only the standby's database goes; the served slot
                // is untouched, and a shortage still retries without
                // renewing freshness.
                match fs::remove_file(&self.slots[standby]) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(io_error(error)),
                }
                let len = fs::metadata(&self.slots[state.served])
                    .map_err(io_error)?
                    .len();
                cloud::check_restore_space(
                    cloud::free_bytes(&self.config.follower_dir),
                    len.saturating_add(cloud::RESTORE_SPACE_MARGIN),
                )?;
                let mut input = fs::File::open(&self.slots[state.served]).map_err(io_error)?;
                let mut output =
                    cloud::create_private_file(&self.slots[standby]).map_err(io_error)?;
                std::io::copy(&mut input, &mut output).map_err(io_error)?;
                output.sync_all().map_err(io_error)?;
                state.reset_standby = false;
            }
            let followed = match head {
                Some(head) => self.sets.follow_archive_ha_with_key(
                    &state.record,
                    &state.manifest,
                    &self.slots[standby],
                    head,
                    self.config.encryption_key.as_ref(),
                    self.config.capacity_bytes,
                )?,
                None => self.sets.follow_archive(
                    &state.record,
                    &state.manifest,
                    &self.slots[standby],
                    self.config.capacity_bytes,
                )?,
            };
            // A recovering authority's frozen base confirms nothing: what is
            // served is recorded, but the earlier anchor is kept.
            let recovering = authority.as_ref().is_some_and(|observed| {
                observed.record.phase == crate::server::authority::Phase::Recovering
            });
            let record = |sequence: u64| {
                if recovering {
                    self.progress.hold(sequence, epoch)
                } else {
                    self.progress.publish(sequence, epoch, anchor, now)
                }
            };
            let (sequence, segments) = match followed {
                Follow::Applied { sequence, segments } => (sequence, segments),
                Follow::Current { sequence } => (sequence, 0),
                Follow::Reseed(reason) => {
                    return Err(error("reader_apply_reseed_required", reason));
                }
            };
            let served = self.progress.applied().0;
            if sequence < served {
                return Err(error(
                    "reader_apply_reseed_required",
                    "the archive head moved backwards",
                ));
            }
            if let Some(target) = &self.config.enrollment_target
                && let Some(advanced) = target
                    .concurrent_checkpoint(&self.sets, head.expect("strict head validated"))?
            {
                state.strict_head = Some(advanced);
                return Ok(Step::Retry);
            }
            if let Some(head) = head {
                self.check_strict_pin(&state.record, head, &state.pin)?;
            }
            if sequence == served {
                if !record(served) {
                    log_clock_invalid();
                    return Ok(Step::Retry);
                }
                if self.config.enrollment_target.is_some() {
                    state.strict_head = head.cloned();
                }
                return Ok(Step::Confirmed);
            }
            if fs::metadata(&self.slots[standby]).map_err(io_error)?.len()
                > self.config.capacity_bytes
            {
                return Err(error(
                    "reader_capacity_exceeded",
                    "the follower exceeds its capacity ceiling",
                ));
            }
            let next = open_copy(&self.slots[standby], self.config.encryption_key.as_ref())?;
            // Publish the position with the handle, but keep strict reads
            // stale until the post-swap authority check outside the lock.
            let strict = self.config.enrollment_target.is_some();
            service
                .swap_reader_generation_with(next, || {
                    self.progress.set_position(sequence, epoch, strict, None);
                })
                .map_err(|e| error("reader_apply_swap_failed", e.to_string()))?;
            state.served = standby;
            if let Some(target) = &self.config.enrollment_target {
                // A retry must extend the installed head, not its predecessor.
                state.strict_head = head.cloned();
                if let Some(advanced) = target
                    .concurrent_checkpoint(&self.sets, head.expect("strict head validated"))?
                {
                    state.strict_head = Some(advanced);
                    return Ok(Step::Retry);
                }
            }
            if let Some(head) = head {
                self.check_strict_pin(&state.record, head, &state.pin)?;
            }
            if !record(sequence) {
                log_clock_invalid();
                return Ok(Step::Retry);
            }
            log_stderr(
                "info",
                "reader_apply",
                json!({
                    "event":"reader_apply_applied","set_id":state.record.set_id,
                    "sequence":sequence,"segments":segments
                })
                .to_string(),
            );
            Ok(Step::Swapped)
        })();
        match result {
            Ok(step) => step,
            Err(error) if state.reset_standby => {
                log_stderr("warn", "reader_apply", json!({
                    "event":"reader_apply_rollover_retry","code":error.code,"reason":error.message
                }).to_string());
                Step::Retry
            }
            Err(error)
                if (error.status == StatusCode::SERVICE_UNAVAILABLE
                    && matches!(
                        error.code,
                        "cloud_store_unavailable" | "writer_authority_unavailable"
                    ))
                    || (error.status == StatusCode::INSUFFICIENT_STORAGE
                        && error.code == "restore_insufficient_space") =>
            {
                Step::Retry
            }
            Err(error) => {
                self.progress
                    .fail(if error.code == "reader_apply_reseed_required" {
                        error.message
                    } else {
                        error.code.into()
                    });
                state.released = release(
                    &self.sets,
                    self.config.isolated_pins,
                    &state.record.set_id,
                    &state.pin,
                    now,
                );
                Step::Failed
            }
        }
    }
}

// A job can install the successor while we restore the sealed predecessor.
// Only the handoff and its revision may change; a rewrite alone is not Ready.
fn sealed_handoff_became_ready(before: &Observed, after: &Observed) -> bool {
    let (Some(frozen), Some(ready)) = (&before.record.maintenance, &after.record.maintenance)
    else {
        return false;
    };
    if frozen.state != MaintenanceState::Frozen
        || ready.state != MaintenanceState::Ready
        || frozen.operation_id != ready.operation_id
        || before.etag == after.etag
        || before.record.revision == after.record.revision
    {
        return false;
    }
    let mut expected = before.record.clone();
    expected.revision.clone_from(&after.record.revision);
    expected.maintenance = Some(ready.clone());
    expected == after.record
}

fn matches_cut(db: &Database, cut: &SealedCut) -> bool {
    db.is_read_only()
        && db.sequence == cut.head.sequence
        && db.lineage().map(cloud::lineage_hex).as_ref() == Some(&cut.lineage)
        && db
            .maintenance_image()
            .is_ok_and(|(digest, bytes)| digest == cut.head.chain_sha256 && bytes == cut.bytes)
}

#[cfg(test)]
mod tests {
    use super::{replica_identity, verify_copy};

    /// ITEM-010: strict enrollment and rollover verify each encrypted copy
    /// before a separate full open, so the check need not hold the payloads.
    /// It still returns what full verification returns and refuses with the
    /// same code and message, an incomplete tail included.
    #[test]
    fn encrypted_verify_copy_does_not_retain_payloads() {
        use crate::maintenance::{self, heavy};
        let dir = tempfile::tempdir().unwrap();
        let key = heavy::key();
        let path = heavy::create(dir.path(), Some(&key), false);
        let expected = maintenance::verify_with_key(&path, &key).unwrap();
        let (checked, peak) = heavy::peak(|| verify_copy(&path, Some(&key)));
        assert_eq!(checked.unwrap(), expected);
        heavy::assert_bounded(peak, "verify_copy");
        let original = std::fs::read(&path).unwrap();
        let other = crate::EncryptionKey::from_bytes([8; 32]);
        let truncated = &original[..1 << 20];
        for (bytes, key, tail) in [(&original[..], &other, false), (truncated, &key, true)] {
            std::fs::write(&path, bytes).unwrap();
            let full = maintenance::verify_with_key(&path, key).unwrap_err();
            assert_eq!(matches!(full, crate::Error::IncompleteTail { .. }), tail);
            let refused = verify_copy(&path, Some(key)).unwrap_err();
            assert_eq!(
                (refused.code, refused.message),
                ("reader_apply_verify_failed", full.to_string())
            );
        }
    }

    fn name(container: Option<&str>, host: Option<&str>, isolated: bool) -> Result<String, String> {
        replica_identity(container.map(Into::into), host.map(Into::into), 1, isolated)
            .map_err(|error| error.code.to_owned())
    }

    /// design-tenant-provisioning ITEM-008: with isolated pins, enrollment
    /// releases every reader pin object carrying this replica's reason and
    /// control recovery selects a stopped replica's pins by it, so two
    /// replicas sharing a name would release each other's live pins. The
    /// legacy record-pin mode keeps its existing derivation unchanged.
    #[test]
    fn isolated_reader_pins_need_an_unambiguous_replica_name() {
        let long = "r".repeat(121);
        // Legacy mode: unchanged, including the colliding fallbacks.
        assert_eq!(name(None, None, false).unwrap(), "pid-1");
        assert_eq!(name(Some(""), Some("host"), false).unwrap(), "");
        assert_eq!(name(Some("a b"), None, false).unwrap(), "a_b");
        assert_eq!(name(Some(&long), None, false).unwrap(), "r".repeat(120));
        // Isolated mode: the platform name, else the host name, verbatim.
        let aca = "tenant-reader--g7-7d9f8c6b5-xk2lp";
        assert_eq!(name(Some(aca), Some("host"), true).unwrap(), aca);
        assert_eq!(
            name(None, Some("host-1.local"), true).unwrap(),
            "host-1.local"
        );
        assert_eq!(
            name(Some(&"r".repeat(120)), None, true).unwrap(),
            "r".repeat(120)
        );
        // Every replica of a container fleet can be `pid-1`; an empty name,
        // a rewritten character or a truncation can equal another replica's.
        for (container, host) in [
            (None, None),
            (Some(""), Some("host")),
            (None, Some("")),
            (Some("a b"), None),
            (Some("a_b/"), None),
            (Some("caf\u{e9}"), None),
            (Some(long.as_str()), None),
        ] {
            assert_eq!(
                name(container, host, true),
                Err("reader_apply_invalid".to_owned()),
                "{container:?} {host:?}"
            );
        }
    }
}
