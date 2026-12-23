//! Operator-acknowledged failover preparation; no election or automatic retry.
//! The opt-in automatic supervisor (`auto_failover`) reuses these steps and makes one attempt.
//!
//! DD-009 S5 G1: both are shortcuts that a managed DD-009 target never
//! takes. Each first asks [`TargetProfiles`] ([`AuthorityProfiles`] in
//! production, CR-S5-1) and refuses anything not positively classified
//! legacy before it writes the target, fences or promotes anything
//! ([`admit_shortcut`]); the transfer itself needs that admission
//! ([`transfer`]).

use std::{ffi::OsString, io::Read, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    authority::{AuthorityError, AuthorityStore, HeadRef, Observed, Phase, WriterProfile},
    backup_policy::ArchiveStatus,
    gateway_mode::{flags, utf8},
    tenant_provisioning::guard::{Guards, Refusal},
};

const FAILOVER_USAGE: &str = "vlite-server failover report|execute --target-file <json> [--shared-key-file <path>] [--archive-status-file <json>] [--observed-sequence <n> --observed-unix-ms <ms>] [execute only, all required: --ack-report-id <id> --expected-epoch <n> --expected-revision <rev> --old-replicas <n>] [execute only, required on a bound authority: --authority-binding <32 lowercase hex>]; unqualified automatic failover (GATE-005 open, off by default): vlite-server failover auto --config <json> | failover policy show|enable|disable --target-file <json>";

struct Request {
    status: Option<ArchiveStatus>,
    observation: Option<WriterObservation>,
    ack: Option<FailoverAck>,
    /// `--authority-binding`: the successor's fresh template binding.
    binding: Option<String>,
}

fn number(name: &str, value: OsString) -> Result<u64, String> {
    utf8(name, value)?
        .parse()
        .map_err(|_| format!("invalid_arguments: {name} must be an unsigned 64-bit integer"))
}

fn identifier(name: &str, value: OsString) -> Result<String, String> {
    let value = utf8(name, value)?;
    if value.is_empty() || value.len() > 256 {
        return Err(format!(
            "invalid_arguments: {name} must contain 1 to 256 UTF-8 bytes"
        ));
    }
    Ok(value)
}

/// Blocking operator command; call off the async runtime.
pub fn failover_command(args: &[OsString]) -> Result<Value, String> {
    match args.first().and_then(|arg| arg.to_str()) {
        Some("auto") => return super::auto_failover::auto_command(&args[1..]),
        Some("policy") => return super::auto_failover::policy_command(&args[1..]),
        _ => {}
    }
    let verb = match args.first().and_then(|arg| arg.to_str()) {
        Some("report") => "report",
        Some("execute") => "execute",
        _ => "invalid",
    };
    let result = (|| {
        let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {FAILOVER_USAGE}");
        if verb == "invalid" {
            return Err(usage("the verb must be report, execute, auto or policy"));
        }
        let mut allowed = vec![
            "--target-file",
            "--shared-key-file",
            "--archive-status-file",
            "--observed-sequence",
            "--observed-unix-ms",
        ];
        if verb == "execute" {
            allowed.extend([
                "--ack-report-id",
                "--expected-epoch",
                "--expected-revision",
                "--old-replicas",
                "--authority-binding",
            ]);
        }
        let mut values = flags(&args[1..], &allowed, FAILOVER_USAGE)?;
        let mut required = |name: &str| {
            values
                .remove(name)
                .ok_or_else(|| usage(&format!("{name} is required")))
        };
        let target = PathBuf::from(required("--target-file")?);
        let ack = if verb == "execute" {
            Some(FailoverAck {
                report_id: identifier("--ack-report-id", required("--ack-report-id")?)?,
                expected_epoch: number("--expected-epoch", required("--expected-epoch")?)?,
                expected_revision: identifier(
                    "--expected-revision",
                    required("--expected-revision")?,
                )?,
                old_replicas: number("--old-replicas", required("--old-replicas")?)?,
            })
        } else {
            None
        };
        let observation = match (
            values.remove("--observed-sequence"),
            values.remove("--observed-unix-ms"),
        ) {
            (None, None) => None,
            (Some(sequence), Some(time)) => Some(WriterObservation {
                sequence: number("--observed-sequence", sequence)?,
                observed_unix_ms: number("--observed-unix-ms", time)?,
            }),
            _ => {
                return Err(
                    "invalid_arguments: --observed-sequence and --observed-unix-ms go together"
                        .into(),
                );
            }
        };
        let binding = values
            .remove("--authority-binding")
            .map(|value| {
                value
                    .into_string()
                    .ok()
                    .filter(|binding| super::authority::valid_binding(binding))
                    .ok_or_else(|| {
                        usage("--authority-binding must be 32 lowercase hexadecimal characters")
                    })
            })
            .transpose()?;
        let status = values
            .remove("--archive-status-file")
            .map(|path| -> Result<ArchiveStatus, String> {
                const LIMIT: u64 = 64 * 1024;
                let mut bytes = Vec::new();
                std::fs::File::open(PathBuf::from(path))
                    .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
                    .map_err(|error| {
                        format!(
                            "invalid_arguments: --archive-status-file cannot be read: {}",
                            error.kind()
                        )
                    })?;
                if bytes.len() as u64 > LIMIT {
                    return Err(
                        "invalid_arguments: --archive-status-file is larger than 64 KiB".into(),
                    );
                }
                serde_json::from_slice::<ArchiveStatus>(&bytes).map_err(|_| {
                    "invalid_arguments: --archive-status-file is not archive status JSON".into()
                })
            })
            .transpose()?;
        let key = values.remove("--shared-key-file").map(PathBuf::from);
        let sets = super::cloud_recovery::connect(&target, key.as_deref())
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        let (meta, prefix) = sets.coordination();
        run(
            &AuthorityStore::new(meta, prefix),
            &AuthorityProfiles,
            Request {
                status,
                observation,
                ack,
                binding,
            },
        )
        .map_err(|error| {
            let description = match error {
                FailoverError::ManagedTarget => {
                    "this target is a managed DD-009 target; only its lifecycle operation may transfer its authority"
                }
                FailoverError::ProfileUnavailable => {
                    "the target's authority record could not be read to establish its profile; nothing was changed"
                }
                FailoverError::FenceUnconfirmed => "old writer must have zero replicas",
                FailoverError::AckMismatch => "acknowledgement does not match the exact report",
                FailoverError::ReportStale => "authority changed since the report",
                FailoverError::Conflict => "authority mutation conflicted",
                FailoverError::Indeterminate => "authority mutation outcome is indeterminate",
                FailoverError::Unavailable => "authority is unavailable",
                FailoverError::Missing => "authority is missing",
                FailoverError::Invalid => "authority is invalid",
                FailoverError::Lifecycle(refusal) => refusal.message(),
            };
            format!("{}: {description}", error.code())
        })
    })();
    let outcome = match &result {
        Ok(_) => "ok",
        Err(error) => error.split(':').next().unwrap_or("internal_error"),
    };
    super::log_stderr(
        if result.is_ok() { "info" } else { "warn" },
        "failover",
        json!({"event": "failover_command", "verb": verb, "outcome": outcome}).to_string(),
    );
    result
}

fn run(
    store: &AuthorityStore,
    profiles: &dyn TargetProfiles,
    request: Request,
) -> Result<Value, FailoverError> {
    let admitted = admit_shortcut(profiles, store).inspect_err(|error| {
        // CR-S5-1: a missing or invalid record keeps the one event its
        // report step logged before admission classified it.
        if matches!(error, FailoverError::Missing | FailoverError::Invalid) {
            refused(error);
        }
    })?;
    let report = build_report(store, request.status.as_ref(), request.observation)?;
    let mut output = json!({"report": report, "text": report.render()});
    if let Some(ack) = request.ack {
        let result = transfer_rebinding(&admitted, &report, &ack, request.binding.as_deref())?;
        output["result"] = json!({"record": result.record, "etag": result.etag});
    }
    Ok(output)
}

/// DD-009 S5 G1: the profile of one failover target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Profile {
    /// Not a DD-009 target, including the legacy shared-SMB managed
    /// profile: the manual and automatic shortcuts apply unchanged.
    Legacy,
    /// A DD-009 managed target. Its authority moves only through its
    /// lifecycle operation (reservation, proofs and the owner-scoped
    /// transfer grant), never through a shortcut. [`AuthorityProfiles`]
    /// makes it from a record created with a writer profile (CR-S5-1).
    Managed,
}

impl Profile {
    /// The profile a validated authority record names (CR-S5-1): a record
    /// created with a writer profile is [`Self::Managed`], one without is
    /// [`Self::Legacy`]. The production classifier ([`AuthorityProfiles`])
    /// and phase two's managed step 4 (decision 23(b)) both read it from
    /// one observation.
    pub(super) fn of(record: &super::authority::Record) -> Self {
        match record.writer_profile {
            None => Self::Legacy,
            Some(WriterProfile::DisposableV1) => Self::Managed,
        }
    }
}

/// Why the target's profile could not be established now (CR-S5-1). A
/// missing or invalid record keeps its legacy failover code; only a store
/// or read failure is `Unreadable` (`failover_profile_unavailable`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProfileUnavailable {
    /// The store could not be read: `failover_profile_unavailable`.
    Unreadable,
    /// There is no record: `failover_authority_missing`.
    Missing,
    /// The record does not parse or validate, an unknown profile
    /// included: `failover_authority_invalid`.
    Invalid,
}

/// DD-009 S5 G1, integrator port: classifies the exact target a shortcut
/// would transfer, the coordination store and prefix of its authority
/// record. A shortcut refuses anything not positively classified
/// [`Profile::Legacy`], an error included, before it touches the target.
/// Each manual command and each supervisor tick asks once.
pub(super) trait TargetProfiles {
    fn profile(&self, target: &AuthorityStore) -> Result<Profile, ProfileUnavailable>;
}

/// Test adapter: every target is [`Profile::Legacy`], the shortcuts'
/// behaviour before DD-009, for the tests that predate target profiles.
/// It is test-only so that wiring it back into a command fails the build.
#[cfg(test)]
pub(super) struct NoManagedTargets;

#[cfg(test)]
impl TargetProfiles for NoManagedTargets {
    fn profile(&self, _: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
        Ok(Profile::Legacy)
    }
}

/// DD-009 CR-S5-1: the production classifier. It reads the target's
/// authority record once: a record created with a writer profile
/// ([`AuthorityStore::create_profiled`]) is [`Profile::Managed`], a record
/// without one is [`Profile::Legacy`], and anything else refuses.
///
/// One read suffices because a record's profile is fixed for its life:
/// only creation (create-only) writes it, every authority transition keeps
/// it, and no product path deletes an authority record. Target guards never
/// classify: a legacy shared-SMB managed tenant holds them too.
pub(super) struct AuthorityProfiles;

impl TargetProfiles for AuthorityProfiles {
    fn profile(&self, target: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
        match target.read() {
            Ok(observed) => Ok(Profile::of(&observed.record)),
            Err(AuthorityError::Missing) => Err(ProfileUnavailable::Missing),
            Err(AuthorityError::Invalid) => Err(ProfileUnavailable::Invalid),
            Err(_) => Err(ProfileUnavailable::Unreadable),
        }
    }
}

/// Test adapter: the same answer for every target.
#[cfg(test)]
impl TargetProfiles for Result<Profile, ProfileUnavailable> {
    fn profile(&self, _: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
        *self
    }
}

/// DD-009 S5 G1: a target admitted to a shortcut. Only [`admit_shortcut`]
/// makes one, from a [`Profile::Legacy`] classification, and [`transfer`]
/// needs one, so no shortcut reaches the authority CAS of a target it did
/// not classify first. It carries the target it was made for.
pub(super) struct Admitted<'a> {
    store: &'a AuthorityStore,
}

/// DD-009 S5 G1: the first step of every shortcut. Anything but a positive
/// legacy classification refuses, before the shortcut reads or writes the
/// target, fences or promotes anything. A managed or unreadable target
/// logs a `failover_refused` event here; a missing or invalid record keeps
/// its legacy codes and events, which the caller owns (CR-S5-1).
pub(super) fn admit_shortcut<'a>(
    profiles: &dyn TargetProfiles,
    store: &'a AuthorityStore,
) -> Result<Admitted<'a>, FailoverError> {
    match profiles.profile(store) {
        Ok(Profile::Legacy) => Ok(Admitted { store }),
        Ok(Profile::Managed) => Err(FailoverError::ManagedTarget),
        Err(ProfileUnavailable::Unreadable) => Err(FailoverError::ProfileUnavailable),
        Err(ProfileUnavailable::Missing) => Err(FailoverError::Missing),
        Err(ProfileUnavailable::Invalid) => Err(FailoverError::Invalid),
    }
    .inspect_err(|error| {
        if matches!(
            error,
            FailoverError::ManagedTarget | FailoverError::ProfileUnavailable
        ) {
            refused(error);
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct WriterObservation {
    pub sequence: u64,
    pub observed_unix_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ArchiveCrossCheck {
    pub last_checkpoint_sequence: Option<u64>,
    pub last_checkpoint_unix_ms: Option<u64>,
    pub failures: u64,
    pub last_error_code: Option<String>,
    pub unpublished_commits: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Loss {
    Known { commits: u64 },
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LossReport {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub report_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub epoch: u64,
    pub revision: String,
    pub phase: Phase,
    pub writer_id_prefix: Option<String>,
    pub archived: Option<HeadRef>,
    /// Authority references have no time; only an exactly matching status
    /// checkpoint can supply this diagnostic, never ownership evidence.
    pub archived_unix_ms: Option<u64>,
    pub archive_status: Option<ArchiveCrossCheck>,
    pub observation: Option<WriterObservation>,
    pub loss: Loss,
}

impl LossReport {
    /// Keep the ID of the original integer-valued report, but never send a
    /// potentially rounded sequence number to a browser.
    pub(super) fn decimal_view(&self) -> impl Serialize {
        api::Report::from(self)
    }

    fn digest(&self) -> Result<String, FailoverError> {
        let mut canonical = self.clone();
        canonical.report_id.clear();
        // Fixed struct field order, explicit nulls, integer positions, no maps.
        let bytes = serde_json::to_vec(&canonical).map_err(|_| FailoverError::Invalid)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    pub fn render(&self) -> String {
        self.render_ending("Acknowledge this report only after the old writer has zero replicas.")
    }

    /// DD-009 decision 23(a): the report's text for a transfer of a
    /// `profile` target. A managed transfer fences the old writer by the
    /// next epoch whether or not it still runs, and nothing claims that it
    /// stopped, so its text never asks for zero replicas. A legacy target's
    /// text is [`Self::render`], unchanged.
    pub(super) fn render_for(&self, profile: Profile) -> String {
        match profile {
            Profile::Legacy => self.render(),
            Profile::Managed => self.render_ending(&format!(
                "The transfer moves the authority to epoch {}, which fences the old writer whether or not it is still running. Acknowledge this report only if losing the commits above is acceptable.",
                self.epoch.saturating_add(1)
            )),
        }
    }

    fn render_ending(&self, ending: &str) -> String {
        let sequence = self
            .archived
            .as_ref()
            .map(|head| head.sequence.to_string())
            .unwrap_or_else(|| "unknown".into());
        let time = self
            .archived_unix_ms
            .map(|time| format!("{time} (archive-status cross-check)"))
            .unwrap_or_else(|| "unknown".into());
        let observed = match self.observation {
            Some(observed) => format!(
                "Observed writer sequence: {}; observed time (unix ms): {}",
                observed.sequence, observed.observed_unix_ms
            ),
            None => "Observed writer position: unknown".into(),
        };
        let loss = match self.loss {
            Loss::Known { commits } => {
                format!("{commits} commits at the observed position; later loss is unknown")
            }
            Loss::Unknown => "unknown".into(),
        };
        let warning = if self.archived.is_some() {
            format!("All commits after archived sequence {sequence} are lost.")
        } else {
            "Archived position is unknown; all commits after it are lost.".into()
        };
        let unpublished = self
            .archive_status
            .as_ref()
            .and_then(|status| status.unpublished_commits)
            .map(|commits| {
                format!("\n{commits} unpublished commits are lost (not authority-archived).")
            })
            .unwrap_or_default();
        format!(
            "Failover loss report: {}\nScope: {}; lineage: {}; epoch: {}; revision: {}; phase: {:?}\nArchived sequence: {sequence}\nArchived time (unix ms): {time}\n{observed}\nLoss: {loss}\n{warning}{unpublished}\n{ending}\n",
            self.report_id, self.scope_id, self.lineage, self.epoch, self.revision, self.phase
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct FailoverAck {
    pub report_id: String,
    pub expected_epoch: u64,
    pub expected_revision: String,
    pub old_replicas: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FailoverError {
    FenceUnconfirmed,
    AckMismatch,
    ReportStale,
    Conflict,
    Indeterminate,
    Unavailable,
    Missing,
    Invalid,
    /// design-tenant-provisioning ITEM-007: a managed lifecycle operation
    /// holds the target, or its guard cannot be read or parsed.
    Lifecycle(Refusal),
    /// DD-009 S5 G1: a managed DD-009 target never takes a shortcut.
    ManagedTarget,
    /// DD-009 S5 G1: the target's profile is unknown, which refuses like
    /// a managed one.
    ProfileUnavailable,
}

impl FailoverError {
    pub fn code(self) -> &'static str {
        match self {
            Self::FenceUnconfirmed => "failover_fence_unconfirmed",
            Self::AckMismatch => "failover_ack_mismatch",
            Self::ReportStale => "failover_report_stale",
            Self::Conflict => "failover_conflict",
            Self::Indeterminate => "failover_indeterminate",
            Self::Unavailable => "failover_authority_unavailable",
            Self::Missing => "failover_authority_missing",
            Self::Invalid => "failover_authority_invalid",
            Self::Lifecycle(refusal) => refusal.code(),
            Self::ManagedTarget => "failover_managed_target",
            Self::ProfileUnavailable => "failover_profile_unavailable",
        }
    }
}

impl std::fmt::Display for FailoverError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for FailoverError {}

impl From<AuthorityError> for FailoverError {
    fn from(error: AuthorityError) -> Self {
        match error {
            AuthorityError::Lost
            | AuthorityError::HeadMoved(_)
            | AuthorityError::Fenced { .. }
            | AuthorityError::Exists => Self::Conflict,
            AuthorityError::Unresolved => Self::Indeterminate,
            AuthorityError::Unavailable => Self::Unavailable,
            AuthorityError::Missing => Self::Missing,
            AuthorityError::Invalid => Self::Invalid,
        }
    }
}

fn refused(error: &FailoverError) {
    super::log_stderr(
        "warn",
        "failover",
        json!({"event": "failover_refused", "code": error.code()}).to_string(),
    );
}

pub(super) fn build_report(
    store: &AuthorityStore,
    status: Option<&ArchiveStatus>,
    observation: Option<WriterObservation>,
) -> Result<LossReport, FailoverError> {
    (|| report_from(&store.read()?, status, observation))().inspect_err(refused)
}

/// DD-009 S5 G5: the loss report of exactly one validated authority
/// observation. It reads nothing, so a caller that keeps `current` as the
/// version its transfer CAS is conditioned on has the report and that
/// version from the same read. The report carries no ETag: a barrier-only
/// change (same record, new ETag) leaves it, and its ID, unchanged.
pub(super) fn report_from(
    current: &Observed,
    status: Option<&ArchiveStatus>,
    observation: Option<WriterObservation>,
) -> Result<LossReport, FailoverError> {
    current.record.validate()?;
    let record = current.record.clone();
    let archived = record.head.or(record.base);
    let sequence = archived.as_ref().map(|head| head.sequence);
    let archive_status = status.map(|status| ArchiveCrossCheck {
        last_checkpoint_sequence: status.last_checkpoint_sequence,
        last_checkpoint_unix_ms: status.last_checkpoint_unix_ms,
        failures: status.failures,
        last_error_code: status.last_error.as_ref().map(|error| error.code.clone()),
        unpublished_commits: status.last_checkpoint_sequence.zip(sequence).and_then(
            |(checkpoint, archived)| (checkpoint > archived).then(|| checkpoint - archived),
        ),
    });
    let loss = match (observation, sequence) {
        (Some(observed), Some(archived))
            if observed.sequence >= archived
                && status
                    .and_then(|status| status.last_checkpoint_sequence)
                    .is_none_or(|checkpoint| checkpoint <= observed.sequence) =>
        {
            Loss::Known {
                commits: observed.sequence - archived,
            }
        }
        _ => Loss::Unknown,
    };
    let mut report = LossReport {
        report_id: String::new(),
        scope_id: record.scope_id,
        lineage: record.lineage,
        epoch: record.epoch,
        revision: record.revision,
        phase: record.phase,
        writer_id_prefix: record
            .writer_id
            .map(|writer| writer.chars().take(8).collect()),
        archived,
        archived_unix_ms: status.and_then(|status| {
            sequence
                .filter(|sequence| Some(*sequence) == status.last_checkpoint_sequence)
                .and(status.last_checkpoint_unix_ms)
        }),
        archive_status,
        observation,
        loss,
    };
    report.report_id = report.digest()?;
    Ok(report)
}

/// The pre-DD-009 transfer of a legacy target, for the tests and probes that
/// predate target profiles: [`NoManagedTargets`] admits it.
#[cfg(test)]
pub(super) fn execute(
    store: &AuthorityStore,
    report: &LossReport,
    ack: &FailoverAck,
) -> Result<Observed, FailoverError> {
    transfer(&admit_shortcut(&NoManagedTargets, store)?, report, ack)
}

/// The acknowledged transfer of an admitted target ([`admit_shortcut`]).
/// Names no binding, so a bound authority (and so unqualified automatic
/// failover of one) is refused `Invalid` before its CAS.
pub(super) fn transfer(
    admitted: &Admitted<'_>,
    report: &LossReport,
    ack: &FailoverAck,
) -> Result<Observed, FailoverError> {
    transfer_rebinding(admitted, report, ack, None)
}

/// [`transfer`] that writes `binding` on the successor: required, and
/// different from the current one, on a bound authority
/// ([`AuthorityStore::prepare_transfer_rebinding`]).
fn transfer_rebinding(
    admitted: &Admitted<'_>,
    report: &LossReport,
    ack: &FailoverAck,
    binding: Option<&str>,
) -> Result<Observed, FailoverError> {
    let store = admitted.store;
    (|| {
        if ack.old_replicas != 0 {
            return Err(FailoverError::FenceUnconfirmed);
        }
        if ack.report_id != report.report_id
            || ack.expected_epoch != report.epoch
            || ack.expected_revision != report.revision
            || report.digest()? != report.report_id
        {
            return Err(FailoverError::AckMismatch);
        }
        let current = store.read()?;
        if current.record.epoch != report.epoch
            || current.record.revision != report.revision
            || current.record.scope_id != report.scope_id
            || current.record.lineage != report.lineage
            || current.record.phase != report.phase
            || current
                .record
                .head
                .as_ref()
                .or(current.record.base.as_ref())
                != report.archived.as_ref()
        {
            return Err(FailoverError::ReportStale);
        }
        // ITEM-007: checked after reading `current`. A hold landing after
        // this check retires `current` before it succeeds (the guard's
        // authority barrier), so the transfer CAS below then loses.
        Guards::of(store)
            .check_transfer()
            .map_err(FailoverError::Lifecycle)?;
        let prepared = store.prepare_transfer_rebinding(
            &current,
            ack.expected_epoch,
            &ack.expected_revision,
            binding,
        )?;
        super::log_stderr(
            "info",
            "failover",
            json!({
                "event": "failover_prepared",
                "old_epoch": current.record.epoch,
                "new_epoch": prepared.record.epoch,
                "report_id": report.report_id,
            })
            .to_string(),
        );
        Ok(prepared)
    })()
    .inspect_err(refused)
}

/// The decimal report is also used by read-only seed review. The failover
/// operation and acknowledgement contracts remain offline.
#[allow(dead_code)]
pub(super) mod api {
    use serde::{Deserialize, Serialize};

    use super::{LossReport, Phase};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(try_from = "String", into = "String")]
    pub(in crate::server) struct DecimalU64(pub(in crate::server::failover) u64);

    impl From<u64> for DecimalU64 {
        fn from(value: u64) -> Self {
            Self(value)
        }
    }

    impl From<DecimalU64> for String {
        fn from(value: DecimalU64) -> Self {
            value.0.to_string()
        }
    }

    impl TryFrom<String> for DecimalU64 {
        type Error = &'static str;

        fn try_from(value: String) -> Result<Self, Self::Error> {
            if value.is_empty()
                || !value.bytes().all(|byte| byte.is_ascii_digit())
                || (value.len() > 1 && value.starts_with('0'))
            {
                return Err("expected a canonical unsigned decimal string");
            }
            value
                .parse::<u64>()
                .map(Self)
                .map_err(|_| "decimal string exceeds u64")
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(in crate::server) struct TargetBinding {
        pub target_id: String,
        pub app_resource_id: String,
        pub environment_resource_id: String,
        pub installation_id: String,
        pub scope_id: String,
        pub lineage: String,
        pub authority_store_id: String,
        pub authority_prefix: String,
        pub route_receipt_digest: String,
        pub lifecycle_generation: DecimalU64,
    }

    impl TargetBinding {
        /// DD-009 decision 23(a): the shape a managed transfer request may
        /// bind. It checks form only; the operation checks the values
        /// against its slot and the authority it observes. The identity
        /// fields take the authority record's own form (`Record::validate`).
        pub(in crate::server) fn valid(&self) -> bool {
            let id = |value: &str| {
                (1..=128).contains(&value.len())
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            };
            let token = |value: &str, max: usize| {
                (1..=max).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
            };
            let arm = |value: &str| token(value, 1024) && value.starts_with("/subscriptions/");
            let hex = |value: &str, len: usize| {
                value.len() == len
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            };
            id(&self.target_id)
                && arm(&self.app_resource_id)
                && arm(&self.environment_resource_id)
                && id(&self.installation_id)
                && id(&self.scope_id)
                && hex(&self.lineage, 16)
                && token(&self.authority_store_id, 512)
                && super::operations::valid_prefix(&self.authority_prefix)
                && hex(&self.route_receipt_digest, 64)
                && self.lifecycle_generation.0 > 0
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum Mode {
        Planned,
        Unplanned,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Diagnostics {
        pub provenance: String,
        pub content_digest: String,
        pub observation: Option<Observation>,
        pub archive_status: Option<ArchiveCrossCheck>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Intent {
        pub target: TargetBinding,
        pub reason: String,
        pub mode: Mode,
        pub diagnostics: Option<Diagnostics>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct OperationIntent {
        pub operation_id: String,
        pub principal: String,
        pub idempotency_key_digest: String,
        pub request_digest: String,
        pub intent: Intent,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum IntentError {
        Conflict,
        Invalid,
    }

    impl OperationIntent {
        /// Pure create/replay semantics. Persistence and journal CAS are out of scope.
        pub fn accept(
            principal: &str,
            key: &str,
            intent: &Intent,
            retained: Option<&Self>,
        ) -> Result<Self, IntentError> {
            if principal.is_empty() || key.is_empty() || key.len() > 256 {
                return Err(IntentError::Invalid);
            }
            let digest = |bytes: &[u8]| format!("{:x}", super::Sha256::digest(bytes));
            use super::Digest;
            let identity = serde_json::to_vec(&("vlite.failover-intent/1", principal, key))
                .map_err(|_| IntentError::Invalid)?;
            let request = serde_json::to_vec(intent).map_err(|_| IntentError::Invalid)?;
            let candidate = Self {
                operation_id: digest(&identity),
                principal: principal.into(),
                idempotency_key_digest: digest(key.as_bytes()),
                request_digest: digest(&request),
                intent: intent.clone(),
            };
            match retained {
                Some(stored) if stored != &candidate => Err(IntentError::Conflict),
                Some(stored) => Ok(stored.clone()),
                None => Ok(candidate),
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Head {
        pub epoch: DecimalU64,
        pub set_id: String,
        pub manifest_sha256: String,
        pub index_sha256: Option<String>,
        pub sequence: DecimalU64,
        pub chain_sha256: String,
    }

    impl From<&super::HeadRef> for Head {
        fn from(head: &super::HeadRef) -> Self {
            Self {
                epoch: head.epoch.into(),
                set_id: head.set_id.clone(),
                manifest_sha256: head.manifest_sha256.clone(),
                index_sha256: head.index_sha256.clone(),
                sequence: head.sequence.into(),
                chain_sha256: head.chain_sha256.clone(),
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Observation {
        pub sequence: DecimalU64,
        pub observed_unix_ms: DecimalU64,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct ArchiveCrossCheck {
        pub last_checkpoint_sequence: Option<DecimalU64>,
        pub last_checkpoint_unix_ms: Option<DecimalU64>,
        pub failures: DecimalU64,
        pub last_error_code: Option<String>,
        pub unpublished_commits: Option<DecimalU64>,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    pub(super) enum Loss {
        Known { commits: DecimalU64 },
        Unknown,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Report {
        pub report_id: String,
        pub scope_id: String,
        pub lineage: String,
        pub epoch: DecimalU64,
        pub revision: String,
        pub phase: Phase,
        pub writer_id_prefix: Option<String>,
        pub archived: Option<Head>,
        pub archived_unix_ms: Option<DecimalU64>,
        pub archive_status: Option<ArchiveCrossCheck>,
        pub observation: Option<Observation>,
        pub loss: Loss,
    }

    impl From<&LossReport> for Report {
        fn from(report: &LossReport) -> Self {
            Self {
                report_id: report.report_id.clone(),
                scope_id: report.scope_id.clone(),
                lineage: report.lineage.clone(),
                epoch: report.epoch.into(),
                revision: report.revision.clone(),
                phase: report.phase,
                writer_id_prefix: report.writer_id_prefix.clone(),
                archived: report.archived.as_ref().map(Into::into),
                archived_unix_ms: report.archived_unix_ms.map(Into::into),
                archive_status: report
                    .archive_status
                    .as_ref()
                    .map(|status| ArchiveCrossCheck {
                        last_checkpoint_sequence: status.last_checkpoint_sequence.map(Into::into),
                        last_checkpoint_unix_ms: status.last_checkpoint_unix_ms.map(Into::into),
                        failures: status.failures.into(),
                        last_error_code: status.last_error_code.clone(),
                        unpublished_commits: status.unpublished_commits.map(Into::into),
                    }),
                observation: report.observation.map(|observation| Observation {
                    sequence: observation.sequence.into(),
                    observed_unix_ms: observation.observed_unix_ms.into(),
                }),
                loss: match report.loss {
                    super::Loss::Known { commits } => Loss::Known {
                        commits: commits.into(),
                    },
                    super::Loss::Unknown => Loss::Unknown,
                },
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Acknowledgement {
        pub actor: String,
        pub report_id: String,
        pub expected_epoch: DecimalU64,
        pub expected_revision: String,
        pub report_generation: DecimalU64,
        pub operation_generation: DecimalU64,
        pub lifecycle_generation: DecimalU64,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub(super) enum OperationPhase {
        Accepted,
        Reserved,
        AwaitingWriterStop,
        VerifyingFence,
        ReportReady,
        Acknowledged,
        TransferPending,
        Reconciling,
        TransferPrepared,
        Cancelled,
        Refused,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct AuthorityRecord {
        pub schema: String,
        pub installation_id: String,
        pub scope_id: String,
        pub lineage: String,
        pub writer_id: Option<String>,
        pub epoch: DecimalU64,
        pub revision: String,
        pub phase: Phase,
        pub base: Option<Head>,
        pub head: Option<Head>,
        pub claimed_unix_ms: Option<DecimalU64>,
        /// Absent for a legacy record, so its bytes are unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub writer_profile: Option<super::super::authority::WriterProfile>,
    }

    impl From<&super::super::authority::Record> for AuthorityRecord {
        fn from(record: &super::super::authority::Record) -> Self {
            Self {
                schema: record.schema.clone(),
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                writer_id: record.writer_id.clone(),
                epoch: record.epoch.into(),
                revision: record.revision.clone(),
                phase: record.phase,
                base: record.base.as_ref().map(Into::into),
                head: record.head.as_ref().map(Into::into),
                claimed_unix_ms: record.claimed_unix_ms.map(Into::into),
                writer_profile: record.writer_profile,
            }
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    pub(super) enum TerminalOutcome {
        TransferPrepared {
            record: Box<AuthorityRecord>,
            etag: String,
        },
        Cancelled,
        Refused {
            code: String,
        },
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct Status {
        pub operation_id: String,
        pub attempt_id: Option<String>,
        pub phase: OperationPhase,
        pub operation_generation: DecimalU64,
        pub lifecycle_generation: DecimalU64,
        pub report_generation: DecimalU64,
        pub report: Option<Report>,
        pub text: Option<String>,
        pub acknowledgement: Option<Acknowledgement>,
        pub refusal_code: Option<String>,
        pub indeterminate: bool,
        pub terminal: Option<TerminalOutcome>,
    }
}

/// Offline journal contract; intentionally not connected to routes or the CLI.
#[allow(dead_code)]
#[path = "failover_operations.rs"]
pub(super) mod operations;

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    use super::*;
    use crate::server::{
        authority::{Claim, HeadRef, WriterProfile},
        backup_policy::LastError,
        cloud_backup::fake::{Fault, Memory, Op},
    };

    const KEY: &str = "test/authority.json";

    fn head(epoch: u64, sequence: u64) -> HeadRef {
        HeadRef {
            epoch,
            set_id: "20261118T000000Z-0123456789abcdef".into(),
            manifest_sha256: "a".repeat(64),
            index_sha256: Some("b".repeat(64)),
            sequence,
            chain_sha256: "c".repeat(64),
        }
    }

    fn setup() -> (Arc<Memory>, Arc<AuthorityStore>, Claim, Observed) {
        let memory = Arc::new(Memory::default());
        let store = Arc::new(AuthorityStore::new(memory.clone(), "test/".into()));
        let prepared = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let (claim, claimed) = store.claim(&prepared, 42).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        (memory, store, claim, served)
    }

    fn observation(sequence: u64) -> WriterObservation {
        WriterObservation {
            sequence,
            observed_unix_ms: 100,
        }
    }

    fn ack(report: &LossReport) -> FailoverAck {
        FailoverAck {
            report_id: report.report_id.clone(),
            expected_epoch: report.epoch,
            expected_revision: report.revision.clone(),
            old_replicas: 0,
        }
    }

    fn assert_no_put<T: std::fmt::Debug>(
        memory: &Arc<Memory>,
        operation: impl FnOnce() -> Result<T, FailoverError>,
        expected: FailoverError,
    ) {
        let before = memory.raw(KEY);
        let puts = Arc::new(AtomicU64::new(0));
        let count = puts.clone();
        memory.hook(Op::Put, KEY, move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(operation().unwrap_err(), expected);
        assert_eq!(memory.raw(KEY), before);
        assert_eq!(puts.load(Ordering::SeqCst), 0);
    }

    fn command(args: &[&str]) -> Result<serde_json::Value, String> {
        failover_command(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    fn request(ack: Option<FailoverAck>) -> Request {
        Request {
            status: None,
            observation: Some(observation(15)),
            ack,
            binding: None,
        }
    }

    fn api_intent() -> api::Intent {
        api::Intent {
            target: api::TargetBinding {
                target_id: "dedicated-writer".into(),
                app_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer".into(),
                environment_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env".into(),
                installation_id: "installation".into(),
                scope_id: "scope".into(),
                lineage: "0123456789abcdef".into(),
                authority_store_id: "trusted-store".into(),
                authority_prefix: "test/".into(),
                route_receipt_digest: "a".repeat(64),
                lifecycle_generation: u64::MAX.into(),
            },
            reason: "operator-requested recovery".into(),
            mode: api::Mode::Unplanned,
            diagnostics: None,
        }
    }

    #[test]
    fn failover_api_u64_round_trips_above_js_safe_integer() {
        fn no_json_numbers(value: &Value) {
            match value {
                Value::Number(_) => panic!("new API u64 fields must not be JSON numbers"),
                Value::Array(values) => values.iter().for_each(no_json_numbers),
                Value::Object(values) => values.values().for_each(no_json_numbers),
                _ => {}
            }
        }

        for value in [0, 1, (1 << 53) + 1, u64::MAX] {
            let decimal = api::DecimalU64::from(value);
            let encoded = serde_json::to_string(&decimal).unwrap();
            assert_eq!(encoded, format!("\"{value}\""));
            assert_eq!(
                serde_json::from_str::<api::DecimalU64>(&encoded).unwrap(),
                decimal
            );
        }
        for invalid in [
            "0",
            "9007199254740993",
            "\"00\"",
            "\"01\"",
            "\"+1\"",
            "\"-1\"",
            "\"1.0\"",
            "\" 1\"",
            "\"1e3\"",
            "\"\"",
            "\"18446744073709551616\"",
        ] {
            assert!(serde_json::from_str::<api::DecimalU64>(invalid).is_err());
        }
        let (_, store, _, served) = setup();
        let archive_status = ArchiveStatus {
            last_checkpoint_sequence: Some(u64::MAX),
            last_checkpoint_unix_ms: Some(u64::MAX),
            failures: u64::MAX,
            ..ArchiveStatus::default()
        };
        let mut report =
            build_report(&store, Some(&archive_status), Some(observation(u64::MAX))).unwrap();
        report.epoch = (1 << 53) + 1;
        report.archived.as_mut().unwrap().sequence = u64::MAX;
        report.archived_unix_ms = Some(u64::MAX);
        let dto = api::Report::from(&report);
        let value = serde_json::to_value(&dto).unwrap();
        no_json_numbers(&value);
        assert_eq!(value["epoch"], "9007199254740993");
        assert_eq!(value["archived"]["sequence"], u64::MAX.to_string());
        assert_eq!(value["observation"]["sequence"], u64::MAX.to_string());
        assert_eq!(serde_json::from_value::<api::Report>(value).unwrap(), dto);
        // The pre-existing CLI report retains JSON numbers.
        assert!(serde_json::to_value(&report).unwrap()["epoch"].is_u64());
        let intent = api_intent();
        let wire = serde_json::to_value(&intent).unwrap();
        assert_eq!(wire["target"]["lifecycle_generation"], u64::MAX.to_string());
        assert_eq!(serde_json::from_value::<api::Intent>(wire).unwrap(), intent);
        let status = api::Status {
            operation_id: "operation".into(),
            attempt_id: Some("attempt".into()),
            phase: api::OperationPhase::TransferPrepared,
            operation_generation: u64::MAX.into(),
            lifecycle_generation: u64::MAX.into(),
            report_generation: u64::MAX.into(),
            report: Some(dto),
            text: Some(report.render()),
            acknowledgement: Some(api::Acknowledgement {
                actor: "admin".into(),
                report_id: report.report_id,
                expected_epoch: report.epoch.into(),
                expected_revision: report.revision,
                report_generation: u64::MAX.into(),
                operation_generation: u64::MAX.into(),
                lifecycle_generation: u64::MAX.into(),
            }),
            refusal_code: None,
            indeterminate: false,
            terminal: Some(api::TerminalOutcome::TransferPrepared {
                record: Box::new(api::AuthorityRecord::from(&served.record)),
                etag: served.etag,
            }),
        };
        let wire = serde_json::to_value(&status).unwrap();
        no_json_numbers(&wire);
        assert_eq!(serde_json::from_value::<api::Status>(wire).unwrap(), status);
    }

    #[test]
    fn failover_operation_same_key_same_input_is_same_operation() {
        let intent = api_intent();
        let first = api::OperationIntent::accept("admin", "key", &intent, None).unwrap();
        let replay = api::OperationIntent::accept("admin", "key", &intent, Some(&first)).unwrap();
        assert_eq!(first, replay);
        assert_ne!(
            first.operation_id,
            api::OperationIntent::accept("other-admin", "key", &intent, None)
                .unwrap()
                .operation_id
        );
        assert_ne!(
            api::OperationIntent::accept("a\0b", "c", &intent, None)
                .unwrap()
                .operation_id,
            api::OperationIntent::accept("a", "b\0c", &intent, None)
                .unwrap()
                .operation_id
        );
    }

    #[test]
    fn failover_operation_same_key_changed_target_conflicts() {
        let intent = api_intent();
        let first = api::OperationIntent::accept("admin", "key", &intent, None).unwrap();
        let mut changed = intent.clone();
        changed.target.app_resource_id.push_str("-other");
        assert_eq!(
            api::OperationIntent::accept("admin", "key", &changed, Some(&first)),
            Err(api::IntentError::Conflict)
        );
        changed = intent;
        changed.reason.push_str(" changed");
        assert_eq!(
            api::OperationIntent::accept("admin", "key", &changed, Some(&first)),
            Err(api::IntentError::Conflict)
        );
    }

    #[test]
    fn failover_command_rejects_unknown_verb() {
        for args in [vec![], vec!["unknown"]] {
            assert_eq!(
                command(&args).unwrap_err(),
                format!(
                    "invalid_arguments: the verb must be report, execute, auto or policy; usage: {FAILOVER_USAGE}"
                )
            );
        }
    }

    #[test]
    fn failover_command_requires_target_file() {
        assert!(
            command(&["report"])
                .unwrap_err()
                .starts_with("invalid_arguments: --target-file is required")
        );
    }

    #[test]
    fn failover_command_observation_flags_go_together() {
        for flag in ["--observed-sequence", "--observed-unix-ms"] {
            assert_eq!(
                command(&["report", "--target-file", "missing", flag, "1"]).unwrap_err(),
                "invalid_arguments: --observed-sequence and --observed-unix-ms go together"
            );
        }
    }

    #[test]
    fn failover_command_execute_requires_ack_flags() {
        let mut args = vec!["execute", "--target-file", "missing"];
        for (flag, value) in [
            ("--ack-report-id", "id"),
            ("--expected-epoch", "1"),
            ("--expected-revision", "rev"),
            ("--old-replicas", "0"),
        ] {
            assert!(
                command(&args)
                    .unwrap_err()
                    .starts_with(&format!("invalid_arguments: {flag} is required"))
            );
            args.extend([flag, value]);
        }
    }

    #[test]
    fn failover_command_never_echoes_values() {
        let secret = "secret-expected-epoch-DO-NOT-PRINT";
        let error = command(&[
            "execute",
            "--target-file",
            "missing",
            "--ack-report-id",
            "id",
            "--expected-epoch",
            secret,
            "--expected-revision",
            "rev",
            "--old-replicas",
            "0",
        ])
        .unwrap_err();
        assert!(error.starts_with("invalid_arguments: --expected-epoch"));
        assert!(!error.contains(secret));
    }

    #[test]
    fn failover_command_archive_status_file_bounds() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("status.json");
        for (bytes, detail) in [
            (vec![b' '; 64 * 1024 + 1], "is larger than 64 KiB"),
            (b"secret-not-json".to_vec(), "is not archive status JSON"),
        ] {
            std::fs::write(&file, bytes).unwrap();
            assert_eq!(
                command(&[
                    "report",
                    "--target-file",
                    "missing",
                    "--archive-status-file",
                    file.to_str().unwrap(),
                ])
                .unwrap_err(),
                format!("invalid_arguments: --archive-status-file {detail}")
            );
        }
    }

    #[test]
    fn failover_run_report_matches_build_report() {
        let (_, store, _, _) = setup();
        let mut request = request(None);
        request.status = Some(ArchiveStatus {
            last_checkpoint_sequence: Some(10),
            last_checkpoint_unix_ms: Some(75),
            ..ArchiveStatus::default()
        });
        let report = build_report(&store, request.status.as_ref(), request.observation).unwrap();
        let output = run(&store, &NoManagedTargets, request).unwrap();
        assert_eq!(output["report"]["report_id"], report.report_id);
        assert_eq!(output["text"], report.render());
        assert!(output.get("result").is_none());
    }

    #[test]
    fn failover_run_execute_prepares_recovering_epoch() {
        let (_, store, _, served) = setup();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let output = run(&store, &NoManagedTargets, request(Some(ack(&report)))).unwrap();
        assert_eq!(output["report"]["report_id"], report.report_id);
        assert_eq!(output["text"], report.render());
        assert_eq!(output["result"]["record"]["epoch"], served.record.epoch + 1);
        assert_eq!(output["result"]["record"]["phase"], "recovering");
        assert!(!output["result"]["etag"].as_str().unwrap().is_empty());
        assert_eq!(store.read().unwrap().record.phase, Phase::Recovering);
    }

    #[test]
    fn failover_run_execute_refuses_nonzero_replicas() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let mut ack = ack(&report);
        ack.old_replicas = 1;
        assert_no_put(
            &memory,
            || run(&store, &NoManagedTargets, request(Some(ack))),
            FailoverError::FenceUnconfirmed,
        );
    }

    #[test]
    fn failover_run_execute_refuses_wrong_report_id() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let mut ack = ack(&report);
        ack.report_id = "wrong".into();
        assert_no_put(
            &memory,
            || run(&store, &NoManagedTargets, request(Some(ack))),
            FailoverError::AckMismatch,
        );
    }

    #[test]
    fn failover_report_uses_authority_head_not_interval() {
        let (_, store, _, served) = setup();
        let status = ArchiveStatus {
            last_checkpoint_sequence: Some(8),
            last_checkpoint_unix_ms: Some(50),
            failures: 7,
            last_error: Some(LastError {
                code: "archive_upload_failed".into(),
                message: "secret diagnostic must not appear".into(),
            }),
            ..ArchiveStatus::default()
        };
        let report = build_report(&store, Some(&status), Some(observation(15))).unwrap();
        assert_eq!(report.archived, served.record.head);
        assert_eq!(report.archived_unix_ms, None);
        assert_eq!(report.loss, Loss::Known { commits: 5 });
        let cross_check = report.archive_status.as_ref().unwrap();
        assert_eq!(cross_check.failures, 7);
        assert_eq!(
            cross_check.last_error_code.as_deref(),
            Some("archive_upload_failed")
        );
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("secret diagnostic"));
        assert!(!json.contains(served.record.writer_id.as_ref().unwrap()));
        assert_eq!(report.writer_id_prefix.as_ref().unwrap().len(), 8);
        let text = report.render();
        assert!(text.contains("Archived sequence: 10"));
        assert!(text.contains("Archived time (unix ms): unknown"));
        assert!(text.contains("Observed writer sequence: 15"));
        assert!(text.contains("All commits after archived sequence 10 are lost."));
    }

    #[test]
    fn failover_report_loss_known_only_with_observation() {
        let (_, store, _, _) = setup();
        for observed in [None, Some(observation(9))] {
            let report = build_report(&store, None, observed).unwrap();
            assert_eq!(report.loss, Loss::Unknown);
        }
        for (sequence, commits) in [(10, 0), (15, 5), (u64::MAX, u64::MAX - 10)] {
            let report = build_report(&store, None, Some(observation(sequence))).unwrap();
            assert_eq!(report.loss, Loss::Known { commits });
        }
        assert!(
            build_report(&store, None, None)
                .unwrap()
                .render()
                .contains("Observed writer position: unknown")
        );
    }

    #[test]
    fn failover_report_unpublished_checkpoint_is_lost() {
        let (_, store, _, _) = setup();
        let status = ArchiveStatus {
            last_checkpoint_sequence: Some(15),
            last_checkpoint_unix_ms: Some(75),
            ..ArchiveStatus::default()
        };
        let report = build_report(&store, Some(&status), Some(observation(20))).unwrap();
        assert_eq!(report.archived.as_ref().unwrap().sequence, 10);
        assert_eq!(report.archived_unix_ms, None);
        assert_eq!(report.loss, Loss::Known { commits: 10 });
        assert_eq!(
            report.archive_status.as_ref().unwrap().unpublished_commits,
            Some(5)
        );
        assert!(report.render().contains("5 unpublished commits are lost"));
        assert_eq!(
            build_report(&store, Some(&status), Some(observation(12)))
                .unwrap()
                .loss,
            Loss::Unknown
        );
        assert_eq!(
            build_report(&store, Some(&status), None).unwrap().loss,
            Loss::Unknown
        );
    }

    #[test]
    fn failover_report_id_is_deterministic() {
        let (_, store, _, _) = setup();
        let first = build_report(&store, None, Some(observation(15))).unwrap();
        let second = build_report(&store, None, Some(observation(15))).unwrap();
        assert_eq!(
            serde_json::to_vec(&first).unwrap(),
            serde_json::to_vec(&second).unwrap()
        );
        let mut canonical = first.clone();
        canonical.report_id.clear();
        let expected = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&canonical).unwrap())
        );
        assert_eq!(first.report_id, expected);
        assert_eq!(first.report_id.len(), 64);
        assert_ne!(
            first.report_id,
            build_report(&store, None, Some(observation(16)))
                .unwrap()
                .report_id
        );
        assert_eq!(first.render(), second.render());
    }

    #[test]
    fn failover_refuses_without_zero_replicas() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        let mut ack = ack(&report);
        ack.old_replicas = 1;
        ack.report_id.clear();
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack),
            FailoverError::FenceUnconfirmed,
        );
        assert!(store.read().is_err(), "refusal must not read authority");
    }

    #[test]
    fn failover_refuses_ack_mismatch() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        for field in 0..3 {
            let mut ack = ack(&report);
            match field {
                0 => ack.report_id.clear(),
                1 => ack.expected_epoch += 1,
                _ => ack.expected_revision.clear(),
            }
            memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
            assert_no_put(
                &memory,
                || execute(&store, &report, &ack),
                FailoverError::AckMismatch,
            );
            assert!(store.read().is_err(), "refusal must not read authority");
        }
    }

    #[test]
    fn failover_report_stale_after_head_advance() {
        let (memory, store, claim, served) = setup();
        let report = build_report(&store, None, None).unwrap();
        store.advance_head(&claim, &served, head(1, 11)).unwrap();
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::ReportStale,
        );
    }

    #[test]
    fn failover_conflict_on_concurrent_transfer() {
        let (memory, store, _, served) = setup();
        let report = build_report(&store, None, None).unwrap();
        let competitor = store.clone();
        let weak_memory = Arc::downgrade(&memory);
        let puts = Arc::new(AtomicU64::new(0));
        let count = puts.clone();
        memory.hook(Op::Put, KEY, move || {
            count.fetch_add(1, Ordering::SeqCst);
            competitor
                .prepare_transfer(&served, served.record.epoch, &served.record.revision)
                .unwrap();
            weak_memory.upgrade().unwrap().hook(Op::Put, KEY, move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
        });
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Conflict
        );
        assert_eq!(puts.load(Ordering::SeqCst), 1);
        assert_eq!(store.read().unwrap().record.epoch, 2);
    }

    #[test]
    fn failover_unknown_applied_succeeds_by_readback() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let prepared = execute(&store, &report, &ack(&report)).unwrap();
        assert_eq!(prepared.record.epoch, 2);
        assert_eq!(prepared, store.read().unwrap());
    }

    #[test]
    fn failover_unknown_unreadable_is_indeterminate() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        memory.fault(Op::Get, KEY, Fault::Refuse, 1, 1);
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Indeterminate
        );
        assert_eq!(store.read().unwrap().record.epoch, 2);
    }

    #[test]
    fn failover_unknown_not_applied_is_conflict() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Conflict
        );
        assert_eq!(store.read().unwrap().record.epoch, 1);
    }

    #[test]
    fn failover_prepares_recovering_epoch_plus_one() {
        let (_, store, claim, served) = setup();
        let report = build_report(&store, None, None).unwrap();
        let prepared = execute(&store, &report, &ack(&report)).unwrap();
        assert_eq!(prepared.record.epoch, served.record.epoch + 1);
        assert_eq!(prepared.record.base, served.record.head);
        assert_eq!(prepared.record.head, None);
        assert_eq!(prepared.record.writer_id, None);
        assert_eq!(prepared.record.phase, Phase::Recovering);
        assert_eq!(prepared.record.claimed_unix_ms, None);
        assert_ne!(prepared.record.revision, served.record.revision);
        let recovering_report = build_report(&store, None, None).unwrap();
        assert_eq!(recovering_report.archived, served.record.head);
        assert!(store.claim(&prepared, 200).is_ok());
        assert!(store.advance_head(&claim, &served, head(1, 11)).is_err());
    }

    #[test]
    fn failover_report_without_archive_is_unknown() {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory, "test/".into());
        store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let report = build_report(&store, None, Some(observation(20))).unwrap();
        assert_eq!(report.archived, None);
        assert_eq!(report.loss, Loss::Unknown);
        assert!(report.render().contains("Archived sequence: unknown"));
    }

    #[test]
    fn failover_matching_checkpoint_time_is_diagnostic() {
        let (_, store, _, _) = setup();
        let status = ArchiveStatus {
            last_checkpoint_sequence: Some(10),
            last_checkpoint_unix_ms: Some(75),
            ..ArchiveStatus::default()
        };
        let report = build_report(&store, Some(&status), None).unwrap();
        assert_eq!(report.archived_unix_ms, Some(75));
        assert!(report.render().contains("75 (archive-status cross-check)"));
    }

    #[test]
    fn failover_authority_errors_refuse_closed() {
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        memory.fault(Op::Put, KEY, Fault::Refuse, 0, 1);
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Unavailable
        );
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::Unavailable,
        );
        memory.set_raw(KEY, b"{}");
        assert_eq!(
            build_report(&store, None, None).unwrap_err(),
            FailoverError::Invalid
        );
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::Invalid,
        );
        memory.remove(KEY);
        assert_eq!(
            build_report(&store, None, None).unwrap_err(),
            FailoverError::Missing
        );
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::Missing,
        );
    }

    #[test]
    fn failover_refuses_a_target_held_by_a_lifecycle_operation() {
        use crate::server::tenant_provisioning::guard::{
            Guards, Refusal,
            tests::{OPERATION, TENANT, held},
        };
        for write_enabled in [false, true] {
            let (memory, store, _, _) = setup();
            let report = build_report(&store, None, None).unwrap();
            held(&memory, "test/", write_enabled);
            assert_no_put(
                &memory,
                || execute(&store, &report, &ack(&report)),
                FailoverError::Lifecycle(Refusal::Reserved),
            );
            assert_eq!(
                FailoverError::Lifecycle(Refusal::Reserved).code(),
                "lifecycle_reserved"
            );
        }
        // An unreadable guard refuses closed; a released one does not.
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        memory.fault(Op::Get, "lifecycle-guard", Fault::Refuse, 0, 1);
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::Lifecycle(Refusal::Unavailable),
        );
        held(&memory, "test/", false);
        Guards::of(&store).release(TENANT, OPERATION).unwrap();
        assert_eq!(
            execute(&store, &report, &ack(&report))
                .unwrap()
                .record
                .epoch,
            2
        );
    }

    /// ITEM-007: a transfer that passed `check_transfer` before a hold and
    /// is still in flight must not land after it. The hold rewrites the
    /// authority unchanged ([`Guards::hold`]), so the transfer's CAS against
    /// the version it read loses; the record, and so the report, stay valid.
    #[test]
    fn a_hold_defeats_an_in_flight_transfer_and_keeps_the_report_valid() {
        use crate::server::tenant_provisioning::guard::{
            Guards, Refusal, State,
            tests::{OPERATION, TENANT},
        };
        let (memory, store, _, _) = setup();
        let report = build_report(&store, None, None).unwrap();
        let before = store.read().unwrap();
        {
            let store = store.clone();
            // Just after `check_transfer` passed, before the transfer's write.
            memory.hook(Op::Put, "authority.json", move || {
                Guards::of(&store).hold(TENANT, OPERATION).unwrap();
            });
        }
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Conflict
        );
        let after = store.read().unwrap();
        assert_eq!(after.record, before.record, "nothing transferred");
        assert_ne!(after.etag, before.etag, "the read version was retired");
        let guards = Guards::of(&store);
        assert_eq!(guards.current().unwrap().unwrap().state, State::Held);
        assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
        // The same report and acknowledgement still apply once released.
        guards.release(TENANT, OPERATION).unwrap();
        assert_eq!(
            execute(&store, &report, &ack(&report))
                .unwrap()
                .record
                .epoch,
            2
        );
    }

    /// DD-009 S5 G5/T5, legacy path: `execute` conditions its CAS on the
    /// observation it validated against the report, never on a version
    /// read after its guard check. A barrier landing right after that check
    /// makes the CAS lose. The barrier changed only the ETag, so the same
    /// report and acknowledgement still apply: `execute` takes a fresh
    /// observation, validates it against the report and transfers.
    #[test]
    fn failover_transfer_cas_uses_the_observation_it_validated() {
        let (memory, store, _, served) = setup();
        let report = build_report(&store, None, None).unwrap();
        let armed = memory.clone();
        memory.hook(Op::Get, "lifecycle-guard.json", move || {
            let barrier = armed.clone();
            armed.hook_nth(0, move || {
                AuthorityStore::new(barrier, "test/".into())
                    .barrier()
                    .unwrap()
                    .unwrap();
            });
        });
        assert_eq!(
            execute(&store, &report, &ack(&report)).unwrap_err(),
            FailoverError::Conflict
        );
        assert!(!memory.disarm_nth(), "the barrier ran");
        let after = store.read().unwrap();
        assert_eq!(after.record, served.record, "nothing transferred");
        assert_ne!(after.etag, served.etag);
        assert_eq!(build_report(&store, None, None).unwrap(), report);
        let transferred = execute(&store, &report, &ack(&report)).unwrap();
        assert_eq!(transferred.record.epoch, served.record.epoch + 1);
        assert_eq!(transferred.record.base, served.record.head);
    }

    /// DD-009 S5 G5: `report_from` is the report of one observation. It
    /// reads nothing, ignores the ETag (a barrier-only change keeps the
    /// report and its ID) and equals what `build_report` makes from the same
    /// record.
    #[test]
    fn failover_report_from_is_the_report_of_one_observation() {
        let (memory, store, _, served) = setup();
        let built = build_report(&store, None, Some(observation(15))).unwrap();
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        let from = report_from(&served, None, Some(observation(15))).unwrap();
        assert_eq!(from, built);
        assert!(store.read().is_err(), "report_from read nothing");
        let retired = Observed {
            etag: format!("{}-retired", served.etag),
            ..served.clone()
        };
        assert_eq!(
            report_from(&retired, None, Some(observation(15))).unwrap(),
            from
        );
        let mut invalid = served;
        invalid.record.lineage.clear();
        assert_eq!(
            report_from(&invalid, None, None).unwrap_err(),
            FailoverError::Invalid
        );
    }

    /// DD-009 S5 G1/T1, manual part: a managed or unclassifiable target
    /// refuses the manual shortcut, the report and execute verbs alike,
    /// with a valid acknowledgement and before the command reads or writes
    /// its store. A legacy target, classified by the same test adapter, is
    /// the unchanged control.
    #[test]
    fn dd009_manual_shortcut_refuses_a_managed_target_before_any_effect() {
        for (answer, refusal) in [
            (Ok(Profile::Managed), FailoverError::ManagedTarget),
            (
                Err(ProfileUnavailable::Unreadable),
                FailoverError::ProfileUnavailable,
            ),
        ] {
            let (memory, store, _, served) = setup();
            let report = build_report(&store, None, Some(observation(15))).unwrap();
            for ack in [Some(ack(&report)), None] {
                memory.hook_nth(0, || {});
                assert_eq!(run(&store, &answer, request(ack)).unwrap_err(), refusal);
                assert!(
                    memory.disarm_nth(),
                    "{refusal}: the command touched the target"
                );
            }
            assert_eq!(store.read().unwrap(), served, "{refusal}");
            assert_eq!(admit_shortcut(&answer, &store).err(), Some(refusal));
        }
        let legacy: Result<Profile, ProfileUnavailable> = Ok(Profile::Legacy);
        let (_, store, _, served) = setup();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let output = run(&store, &legacy, request(None)).unwrap();
        assert_eq!(output["report"]["report_id"], report.report_id);
        let output = run(&store, &legacy, request(Some(ack(&report)))).unwrap();
        assert_eq!(output["result"]["record"]["epoch"], served.record.epoch + 1);
        assert_eq!(store.read().unwrap().record.phase, Phase::Recovering);
    }

    /// DD-009 S5 review CR-S5-6: each admission refusal emits exactly one
    /// warn `failover_refused` event with its code. The body runs in a child
    /// process, alone: the log buffer is process-wide, and other tests emit
    /// the same events in parallel.
    #[test]
    fn dd009_each_admission_refusal_emits_one_warn_event() {
        const CHILD: &str = "VLITE_DD009_REFUSAL_LOG_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "server::failover::tests::dd009_each_admission_refusal_emits_one_warn_event",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let (memory, store, _, served) = setup();
        let (_, _, _, since) = crate::server::logs::buffer().snapshot();
        for (answer, refusal) in [
            (Ok(Profile::Managed), FailoverError::ManagedTarget),
            (
                Err(ProfileUnavailable::Unreadable),
                FailoverError::ProfileUnavailable,
            ),
        ] {
            memory.hook_nth(0, || {});
            assert_eq!(admit_shortcut(&answer, &store).err(), Some(refusal));
            assert!(
                memory.disarm_nth(),
                "{refusal}: admission touched the target"
            );
        }
        assert_eq!(store.read().unwrap(), served);
        let (entries, ..) = crate::server::logs::buffer().snapshot();
        let refusals: Vec<_> = entries
            .iter()
            .filter(|entry| {
                entry.seq > since
                    && entry.target == "failover"
                    && entry.fields["event"] == "failover_refused"
            })
            .map(|entry| (entry.level, entry.fields["code"].clone()))
            .collect();
        assert_eq!(
            refusals,
            [
                ("warn", json!("failover_managed_target")),
                ("warn", json!("failover_profile_unavailable")),
            ]
        );
    }

    /// DD-009 S5 review CR-S5-7: one classification per admission. An
    /// unavailable answer refuses the attempt, which does not ask again even
    /// when a second answer would be legacy, and touches nothing.
    #[test]
    fn dd009_admission_does_not_retry_an_unavailable_profile() {
        struct UnavailableOnce(std::cell::Cell<usize>);
        impl TargetProfiles for UnavailableOnce {
            fn profile(&self, _: &AuthorityStore) -> Result<Profile, ProfileUnavailable> {
                self.0.set(self.0.get() + 1);
                if self.0.get() == 1 {
                    Err(ProfileUnavailable::Unreadable)
                } else {
                    Ok(Profile::Legacy)
                }
            }
        }
        let (memory, store, _, served) = setup();
        let profiles = UnavailableOnce(std::cell::Cell::new(0));
        memory.hook_nth(0, || {});
        assert_eq!(
            admit_shortcut(&profiles, &store).err(),
            Some(FailoverError::ProfileUnavailable)
        );
        assert_eq!(profiles.0.get(), 1, "the admission asked again");
        assert!(memory.disarm_nth(), "the admission touched the target");
        assert_eq!(store.read().unwrap(), served);
    }

    /// Records each store call by kind, then delegates.
    struct Counted {
        inner: Arc<Memory>,
        calls: std::sync::Mutex<Vec<&'static str>>,
    }

    impl Counted {
        fn note(&self, call: &'static str) {
            self.calls.lock().unwrap().push(call);
        }
    }

    impl crate::server::cloud_backup::ObjectStore for Counted {
        fn get(
            &self,
            name: &str,
            max: u64,
        ) -> Result<crate::server::cloud_backup::Blob, crate::server::cloud_backup::StoreError>
        {
            self.note("get");
            self.inner.get(name, max)
        }

        fn download(
            &self,
            name: &str,
            out: &mut dyn std::io::Write,
            max: u64,
        ) -> Result<u64, crate::server::cloud_backup::StoreError> {
            self.note("download");
            self.inner.download(name, out, max)
        }

        fn put(
            &self,
            name: &str,
            bytes: &[u8],
            cond: crate::server::cloud_backup::Cond<'_>,
        ) -> Result<String, crate::server::cloud_backup::StoreError> {
            self.note("put");
            self.inner.put(name, bytes, cond)
        }

        fn put_file(
            &self,
            name: &str,
            path: &std::path::Path,
            cond: crate::server::cloud_backup::Cond<'_>,
        ) -> Result<String, crate::server::cloud_backup::StoreError> {
            self.note("put_file");
            self.inner.put_file(name, path, cond)
        }

        fn delete(&self, name: &str) -> Result<(), crate::server::cloud_backup::StoreError> {
            self.note("delete");
            self.inner.delete(name)
        }

        fn list(
            &self,
            prefix: &str,
        ) -> Result<Vec<String>, crate::server::cloud_backup::StoreError> {
            self.note("list");
            self.inner.list(prefix)
        }
    }

    fn marked(_: &Arc<Memory>, store: &AuthorityStore) {
        store
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
    }

    fn legacy(_: &Arc<Memory>, store: &AuthorityStore) {
        store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
    }

    fn with_profile_value(memory: &Arc<Memory>, store: &AuthorityStore) {
        legacy(memory, store);
        let text = String::from_utf8(memory.raw(KEY).unwrap()).unwrap();
        let edited = format!(
            "{},\"writer_profile\":\"disposable-v2\"}}",
            text.strip_suffix('}').unwrap()
        );
        memory.set_raw(KEY, edited.as_bytes());
    }

    /// DD-009 CR-S5-1: the production classifier makes one read of the
    /// target's authority record and writes nothing. Only the
    /// `disposable-v1` marker is managed and only a readable unmarked record
    /// is legacy. From that same read a missing record is `Missing`, an
    /// invalid one (an unknown profile included) `Invalid`, and only a
    /// failed store read `Unreadable`.
    #[test]
    fn dd009_authority_profiles_classify_from_one_read_of_the_record() {
        type Prepare = fn(&Arc<Memory>, &AuthorityStore);
        let rows: [(&str, Prepare, Result<Profile, ProfileUnavailable>); 9] = [
            ("managed", marked, Ok(Profile::Managed)),
            (
                "managed after a transfer",
                |memory, store| {
                    marked(memory, store);
                    let created = store.read().unwrap();
                    store
                        .prepare_transfer(&created, 1, &created.record.revision)
                        .unwrap();
                },
                Ok(Profile::Managed),
            ),
            ("legacy", legacy, Ok(Profile::Legacy)),
            (
                "legacy, serving",
                |_, store| {
                    let created = store
                        .create("installation", "scope", "0123456789abcdef")
                        .unwrap();
                    let (claim, claimed) = store.claim(&created, 42).unwrap();
                    store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
                },
                Ok(Profile::Legacy),
            ),
            ("missing", |_, _| {}, Err(ProfileUnavailable::Missing)),
            (
                "unreadable",
                |memory, store| {
                    legacy(memory, store);
                    memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
                },
                Err(ProfileUnavailable::Unreadable),
            ),
            (
                "unknown read outcome",
                |memory, store| {
                    legacy(memory, store);
                    memory.fault(Op::Get, KEY, Fault::Before, 0, 1);
                },
                Err(ProfileUnavailable::Unreadable),
            ),
            (
                "invalid",
                |memory, _| memory.set_raw(KEY, b"{}"),
                Err(ProfileUnavailable::Invalid),
            ),
            (
                "unknown profile",
                with_profile_value,
                Err(ProfileUnavailable::Invalid),
            ),
        ];
        for (name, prepare, expected) in rows {
            let memory = Arc::new(Memory::default());
            prepare(
                &memory,
                &AuthorityStore::new(memory.clone(), "test/".into()),
            );
            let before = memory.raw(KEY);
            let counted = Arc::new(Counted {
                inner: memory.clone(),
                calls: std::sync::Mutex::default(),
            });
            let target = AuthorityStore::new(counted.clone(), "test/".into());
            assert_eq!(AuthorityProfiles.profile(&target), expected, "{name}");
            assert_eq!(*counted.calls.lock().unwrap(), ["get"], "{name}");
            assert_eq!(memory.raw(KEY), before, "{name}");
        }
    }

    /// DD-009 CR-S5-1: through the production classifier, the manual
    /// shortcut refuses a marked target before any effect, report included,
    /// and still reports and transfers a legacy one.
    #[test]
    fn dd009_the_production_classifier_refuses_a_marked_target_before_any_effect() {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        marked(&memory, &store);
        let created = store.read().unwrap();
        let (claim, claimed) = store.claim(&created, 42).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        for ack in [None, Some(ack(&report))] {
            assert_no_put(
                &memory,
                || run(&store, &AuthorityProfiles, request(ack)),
                FailoverError::ManagedTarget,
            );
        }
        assert_eq!(store.read().unwrap(), served);
        let (_, store, _, served) = setup();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let output = run(&store, &AuthorityProfiles, request(Some(ack(&report)))).unwrap();
        assert_eq!(output["result"]["record"]["epoch"], served.record.epoch + 1);
        assert_eq!(store.read().unwrap().record.phase, Phase::Recovering);
    }

    fn missing(_: &Arc<Memory>, _: &AuthorityStore) {}

    fn invalid(memory: &Arc<Memory>, _: &AuthorityStore) {
        memory.set_raw(KEY, b"{}");
    }

    /// DD-009 CR-S5-1 (approval change 1): for a missing or invalid record
    /// the production classifier keeps the legacy codes, for report and
    /// execute alike. That is exactly what the shortcut answered when every
    /// target was legacy, and nothing is written.
    #[test]
    fn dd009_a_missing_or_invalid_record_keeps_its_legacy_codes() {
        type Prepare = fn(&Arc<Memory>, &AuthorityStore);
        let rows: [(Prepare, FailoverError); 3] = [
            (missing, FailoverError::Missing),
            (invalid, FailoverError::Invalid),
            (with_profile_value, FailoverError::Invalid),
        ];
        let stale = FailoverAck {
            report_id: "report".into(),
            expected_epoch: 1,
            expected_revision: "0".repeat(32),
            old_replicas: 0,
        };
        for (prepare, code) in rows {
            for ack in [None, Some(stale.clone())] {
                let answers: Vec<_> =
                    [&AuthorityProfiles as &dyn TargetProfiles, &NoManagedTargets]
                        .into_iter()
                        .map(|profiles| {
                            let memory = Arc::new(Memory::default());
                            let store = AuthorityStore::new(memory.clone(), "test/".into());
                            prepare(&memory, &store);
                            let before = memory.raw(KEY);
                            let answer = run(&store, profiles, request(ack.clone())).unwrap_err();
                            assert_eq!(memory.raw(KEY), before, "{code}");
                            answer
                        })
                        .collect();
                assert_eq!(answers, [code, code], "{code}");
            }
        }
    }

    /// DD-009 CR-S5-1 (approval change 1): a manual run against a missing or
    /// invalid record emits the one warn `failover_refused` event it always
    /// did, with the legacy code, whichever classifier admitted it. The body
    /// runs in a child process, alone, because the log buffer is
    /// process-wide.
    #[test]
    fn dd009_a_missing_or_invalid_record_keeps_its_one_manual_event() {
        const CHILD: &str = "VLITE_DD009_LEGACY_EVENT_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "server::failover::tests::dd009_a_missing_or_invalid_record_keeps_its_one_manual_event",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
        let events = |profiles: &dyn TargetProfiles| {
            let (_, _, _, since) = crate::server::logs::buffer().snapshot();
            for prepare in [missing, invalid] {
                let memory = Arc::new(Memory::default());
                let store = AuthorityStore::new(memory.clone(), "test/".into());
                prepare(&memory, &store);
                run(&store, profiles, request(None)).unwrap_err();
            }
            let (entries, ..) = crate::server::logs::buffer().snapshot();
            entries
                .iter()
                .filter(|entry| {
                    entry.seq > since
                        && entry.target == "failover"
                        && entry.fields["event"] == "failover_refused"
                })
                .map(|entry| (entry.level, entry.fields["code"].clone()))
                .collect::<Vec<_>>()
        };
        let expected = [
            ("warn", json!("failover_authority_missing")),
            ("warn", json!("failover_authority_invalid")),
        ];
        assert_eq!(events(&NoManagedTargets), expected);
        assert_eq!(events(&AuthorityProfiles), expected);
    }

    #[test]
    fn failover_error_codes_are_stable() {
        for (error, code) in [
            (
                FailoverError::FenceUnconfirmed,
                "failover_fence_unconfirmed",
            ),
            (FailoverError::AckMismatch, "failover_ack_mismatch"),
            (FailoverError::ReportStale, "failover_report_stale"),
            (FailoverError::Conflict, "failover_conflict"),
            (FailoverError::Indeterminate, "failover_indeterminate"),
            (FailoverError::Unavailable, "failover_authority_unavailable"),
            (FailoverError::Missing, "failover_authority_missing"),
            (FailoverError::Invalid, "failover_authority_invalid"),
            (FailoverError::ManagedTarget, "failover_managed_target"),
            (
                FailoverError::ProfileUnavailable,
                "failover_profile_unavailable",
            ),
        ] {
            assert_eq!(error.code(), code);
        }
    }

    /// The opt-in template binding: an explicit transfer of a bound
    /// authority must name a fresh replacement, refused before any write
    /// when missing or reused, and the unqualified (automatic) transfer
    /// path, which names none, refuses a bound authority too.
    #[test]
    fn a_bound_authority_moves_only_to_a_fresh_binding() {
        const BOUND: &str = "00112233445566778899aabbccddeeff";
        const REBOUND: &str = "ffeeddccbbaa99887766554433221100";
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let prepared = store
            .create_bound(
                "installation",
                "scope",
                "0123456789abcdef",
                None,
                Some(BOUND),
            )
            .unwrap();
        let (claim, claimed) = store.claim_bound(&prepared, Some(BOUND), 42).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        let report = build_report(&store, None, Some(observation(15))).unwrap();
        let with = |binding: Option<&str>| Request {
            binding: binding.map(str::to_owned),
            ..request(Some(ack(&report)))
        };
        for binding in [None, Some(BOUND)] {
            assert_no_put(
                &memory,
                || run(&store, &AuthorityProfiles, with(binding)),
                FailoverError::Invalid,
            );
        }
        assert_no_put(
            &memory,
            || execute(&store, &report, &ack(&report)),
            FailoverError::Invalid,
        );
        assert_eq!(store.read().unwrap(), served);
        let output = run(&store, &AuthorityProfiles, with(Some(REBOUND))).unwrap();
        assert_eq!(output["result"]["record"]["binding"], REBOUND);
        let moved = store.read().unwrap().record;
        assert_eq!(moved.epoch, 2);
        assert_eq!(moved.binding.as_deref(), Some(REBOUND));

        let execute_args = [
            "execute",
            "--target-file",
            "missing-target.json",
            "--ack-report-id",
            "report",
            "--expected-epoch",
            "1",
            "--expected-revision",
            "revision",
            "--old-replicas",
            "0",
            "--authority-binding",
        ];
        for bad in [
            "",
            "00112233",
            &BOUND.to_uppercase(),
            "do-not-echo-this-value",
        ] {
            let error = command(&[&execute_args[..], &[bad]].concat()).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: --authority-binding must be"),
                "{error}"
            );
            assert!(!error.contains("do-not-echo-this-value"), "{error}");
        }
        let error = command(&[
            "report",
            "--target-file",
            "missing-target.json",
            "--authority-binding",
            BOUND,
        ])
        .unwrap_err();
        assert!(
            error.contains("is not an option of this command"),
            "{error}"
        );
    }
}
