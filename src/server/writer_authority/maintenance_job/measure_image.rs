//! Offline encrypted archive exercise. Only the scratch copy and a reader
//! pin are writable. No writer attempt, capacity approval or claim is made.

use super::*;
use crate::server::{
    ApiError,
    authority::{HeadRef, Phase, Record},
    cloud_backup::{self as cloud, Sets, archive::RestorePlan, work::Spool},
    freshness_clock, ops,
    writer_authority::{
        ClaimedAttempt, check_fetched, image,
        image::capacity::{CapacityFile, Volume},
        mismatch, restore_error,
    },
};

const USAGE: &str = "vlite-server maintenance measure-image --target-file <json> [--shared-key-file <path>] --work-dir <empty-dir> --scratch-bytes <n> --expected-epoch <n> --expected-revision <32 lowercase hex> [--encryption-key-file <path>] [--writer-image-capacity-file <json> --archive-policy-file <json>]";

pub(super) fn command(
    args: &[OsString],
    env: KeyEnv,
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
    now: u64,
) -> Result<Value, String> {
    let invalid = |msg: &str| format!("invalid_arguments: {msg}; usage: {USAGE}");
    let mut values = flags(
        args,
        &[
            "--target-file",
            "--shared-key-file",
            "--work-dir",
            "--scratch-bytes",
            "--expected-epoch",
            "--expected-revision",
            "--encryption-key-file",
            "--writer-image-capacity-file",
            "--archive-policy-file",
        ],
        USAGE,
    )?;
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| invalid(&format!("{name} is required")))
    };
    let number = |name, value: OsString| {
        utf8(name, value)?
            .parse::<u64>()
            .ok()
            .filter(|n| *n != 0)
            .ok_or_else(|| invalid(&format!("{name} must be a positive integer")))
    };
    let target = PathBuf::from(required("--target-file")?);
    let work = PathBuf::from(required("--work-dir")?);
    let budget = number("--scratch-bytes", required("--scratch-bytes")?)?;
    let epoch = number("--expected-epoch", required("--expected-epoch")?)?;
    let revision = utf8("--expected-revision", required("--expected-revision")?)?;
    if !valid_operation(&revision) {
        return Err(invalid("invalid --expected-revision"));
    }
    let key = encryption_key(values.remove("--encryption-key-file"), env)?
        .ok_or_else(|| invalid("an encryption key is required"))?;
    let shared = values.remove("--shared-key-file").map(PathBuf::from);
    let capacity = values.remove("--writer-image-capacity-file");
    let policy = values.remove("--archive-policy-file");
    if capacity.is_some() != policy.is_some() {
        return Err(invalid(
            "--writer-image-capacity-file and --archive-policy-file must be supplied together",
        ));
    }
    check_scratch(&work)?;
    let mut authority = connect(&target, shared.as_deref())?;
    let trial = if let (Some(capacity), Some(policy)) = (capacity, policy) {
        authority.validate_archive_policy(Path::new(&policy))?;
        let limits = authority
            .policy
            .as_ref()
            .and_then(|policy| policy.disposable_writer)
            .filter(|limits| limits.max_unarchived_bytes > 0 && limits.max_unarchived_commits > 0)
            .ok_or_else(|| invalid("a replacement needs positive disposable_writer limits"))?;
        Some(Trial::Replacement {
            file: Box::new(CapacityFile::load(Path::new(&capacity))?),
            growth: limits.max_unarchived_bytes,
        })
    } else {
        None
    };
    let observed = authority.store.read().map_err(describe)?;
    if observed.record.epoch != epoch || observed.record.revision != revision {
        return Err(conflict());
    }
    measure(
        &authority.sets,
        &observed,
        &key,
        &work,
        budget,
        || Ok(now),
        trial,
    )
    .map(|(report, _)| report)
}

fn conflict() -> String {
    fail(
        "writer_authority_conflict",
        "the archive or its owner changed",
    )
}

fn check_scratch(work: &Path) -> Result<(), String> {
    if !std::fs::symlink_metadata(work)
        .map_err(io("inspect scratch"))?
        .is_dir()
        || std::fs::read_dir(work)
            .map_err(io("list scratch"))?
            .next()
            .is_some()
    {
        return Err(fail(
            "invalid_arguments",
            "the scratch path must be an empty, real directory",
        ));
    }
    Ok(())
}

/// Proposed inputs only. A native probe and an encrypted restore do not
/// prove the replica quota, the image's provenance or a workload ceiling.
pub(in crate::server) struct CapacityTrial<'a> {
    pub record: &'a str,
    pub record_sha256: &'a str,
    pub binary_sha256: &'a str,
    pub growth: u64,
    pub allowance: u64,
}

impl CapacityTrial<'_> {
    fn check(
        &self,
        root: &image::Root,
        plan: RestorePlan,
        platform: &image::capacity::Platform,
        volume: image::probe::VolumeMeasurement,
    ) -> Result<(image::capacity::CapacityFile, Value), String> {
        let line = image::probe::manifest("root", platform, volume).to_string();
        let usage = image::capacity::measure(root.path())
            .map_err(|e| image::capacity_refusal("measure candidate root", &e, true))?;
        let (file, report) = self.admit(plan, &line, Some(usage))?;
        file.check_platform(root)
            .map_err(|_| image::capacity_invalid("the candidate executable does not match"))?;
        Ok((file, report))
    }

    /// Reproduce candidate bytes on the controller, not a new measurement
    /// or a qualification of the writer's volume.
    pub(in crate::server) fn reproduce(
        &self,
        plan: RestorePlan,
        line: &str,
    ) -> Result<image::capacity::CapacityFile, String> {
        self.admit(plan, line, None).map(|(file, _)| file)
    }

    fn admit(
        &self,
        plan: RestorePlan,
        line: &str,
        usage: Option<image::capacity::Usage>,
    ) -> Result<(image::capacity::CapacityFile, Value), String> {
        use crate::server::image_quarantine::CapacitySample;
        use image::capacity::{admit, generator};

        let invalid =
            || image::capacity_invalid("the candidate record or executable does not match");
        if self.record.len() as u64 > image::capacity::MAX_CAPACITY_FILE_BYTES
            || line.len() as u64 > image::capacity::MAX_CAPACITY_FILE_BYTES
            || sha_hex(self.record.as_bytes()) != self.record_sha256
            || plan.segments != 0
        {
            return Err(invalid());
        }
        let (bytes, largest, volume) = generator::trial(self.record.as_bytes(), line.as_bytes())
            .map_err(image::capacity_invalid)?;
        let file = CapacityFile::parse(&bytes)?;
        if file.platform.binary_sha256 != self.binary_sha256 {
            return Err(invalid());
        }
        let insufficient = || {
            restore_error(image::space_error(
                "candidate cannot host the encrypted writer",
            ))
        };
        let restore = file.restore_peak(&plan).map_err(|_| insufficient())?;
        // This is an empty scratch root, not the writer's ledger. Use the
        // smaller free count if the filesystem changed during the probe.
        let fresh = CapacitySample {
            writer_profile: "disposable-v1".into(),
            volume: String::new(),
            used: usage.as_ref().map_or(0, |u| u.used),
            reserved: 0,
            reserved_inodes: 0,
            overhead: file.overhead_bytes,
            budget: file.budget_bytes,
            available_bytes: usage.as_ref().map_or(volume.available_bytes, |u| {
                volume.available_bytes.min(u.available_bytes)
            }),
            available_inodes: usage.as_ref().map_or(volume.available_inodes, |u| {
                volume.available_inodes.min(u.available_inodes)
            }),
            free_reserve: file.free_reserve_bytes,
            revision: 0,
            measurement: Some(file.measurement()),
        };
        let ceiling = file.restore_envelope.max_database_bytes;
        if file
            .budget_bytes
            .checked_add(file.free_reserve_bytes)
            .is_none_or(|bytes| bytes > self.allowance || bytes > fresh.available_bytes)
            || plan
                .database
                .checked_add(self.growth)
                .is_none_or(|bytes| bytes > ceiling)
            || ceiling > largest
            || largest > file.budget_bytes
        {
            return Err(insufficient());
        }
        // The empty scratch measurement excludes the replacement writer's
        // own files. Check the whole mounted envelope, not just seed growth.
        ClaimedAttempt::baseline_fit(&file, ceiling, self.growth).map_err(|_| insufficient())?;
        // Unlike the running writer, this scratch root does not yet hold
        // capacity-v1, its lock, volume identity and ledger. Their bytes
        // are in the restart budget checked above, but not their inodes.
        let opened = CapacitySample {
            available_inodes: fresh
                .available_inodes
                .checked_sub(4)
                .ok_or_else(insufficient)?,
            ..fresh
        };
        admit(&opened, &restore).map_err(|_| insufficient())?;
        ClaimedAttempt::admit_planned(&opened, ceiling, self.growth).map_err(|_| insufficient())?;
        let report = json!({
            "record_sha256":self.record_sha256, "measurement_line":line,
            "measurement_sha256":file.measurement_sha256, "capacity_file_sha256":file.file_sha256,
            "largest_spool_bytes":largest, "root_used_bytes":fresh.used,
            "available_bytes":fresh.available_bytes, "available_inodes":fresh.available_inodes,
        });
        Ok((file, report))
    }
}

enum Trial<'a> {
    Seed(CapacityTrial<'a>),
    Replacement {
        file: Box<CapacityFile>,
        growth: u64,
    },
}

fn check_replacement(
    dir: &Path,
    plan: RestorePlan,
    file: &CapacityFile,
    growth: u64,
) -> Result<Value, String> {
    let peak = file.restore_peak(&plan).map_err(|_| {
        restore_error(image::space_error(
            "the archive exceeds the replacement restore envelope",
        ))
    })?;
    // Sample a genuine fresh ledger on this filesystem, then remove it
    // before the exercise counts the restored database and both spools.
    let ledger = cloud::private_dir(dir, "replacement-").map_err(io("create replacement root"))?;
    let result = (|| {
        let root = image::validate_root(ledger.path())?;
        file.check_platform(&root).map_err(|_| {
            image::capacity_invalid("the replacement platform or executable differs")
        })?;
        let volume = Volume::open(&root, file).map_err(|error| {
            image::capacity_refusal("open the replacement capacity ledger", &error, false)
        })?;
        ClaimedAttempt::admit_keyed_restore(&volume, plan, &peak, growth)
    })();
    ledger.close().map_err(io("remove replacement root"))?;
    let required = result?;
    Ok(json!({
        "writer_profile":"disposable-v1", "capacity_file_sha256":file.file_sha256,
        "growth_bytes":growth, "budget_bytes":file.budget_bytes,
        "restart_budget_bytes":required
    }))
}

/// Keep the resolved key in custody and use only the caller's archive
/// connection. Keep the exact trial file separate from the public report.
pub(in crate::server) fn measure_encrypted_image(
    sets: &Sets,
    observed: &Observed,
    key: &crate::EncryptionKey,
    work: &Path,
    budget: u64,
    before_pin: impl FnOnce() -> Result<u64, ApiError>,
    trial: Option<CapacityTrial<'_>>,
) -> Result<(Value, Option<CapacityFile>), String> {
    measure(
        sets,
        observed,
        key,
        work,
        budget,
        before_pin,
        trial.map(Trial::Seed),
    )
}

fn measure(
    sets: &Sets,
    observed: &Observed,
    key: &crate::EncryptionKey,
    work: &Path,
    budget: u64,
    before_pin: impl FnOnce() -> Result<u64, ApiError>,
    trial: Option<Trial<'_>>,
) -> Result<(Value, Option<CapacityFile>), String> {
    check_scratch(work)?;
    let scratch = cloud::private_dir(work, "encrypted-exercise-").map_err(io("create scratch"))?;
    let result = (|| {
        let root = image::validate_root(scratch.path())?;
        let dir = root.path();
        let platform = image::capacity::observe_platform(dir).map_err(|_| {
            fail(
                "writer_image_measurement_unavailable",
                "cannot identify the platform",
            )
        })?;
        if image::capacity::fresh_binary_sha256().as_ref() != Some(&platform.binary_sha256) {
            return Err(fail(
                "writer_image_measurement_unavailable",
                "cannot confirm the running executable",
            ));
        }
        let (objects, prefix) = sets.coordination();
        let store = AuthorityStore::new(objects, prefix);
        let record = &observed.record;
        if observed.etag.trim().is_empty() || store.read().map_err(describe)? != *observed {
            return Err(conflict());
        }
        let owner = || Sets::read_owner(&*store.objects(), store.prefix()).map_err(restore_error);
        let initial_owner = owner()?.ok_or_else(conflict)?;
        if initial_owner.0 != record.installation_id || initial_owner.1.trim().is_empty() {
            return Err(conflict());
        }
        let (source, head) = match record.phase {
            Phase::Serving => {
                sets.installed_manifest(record).map_err(restore_error)?;
                ("head", record.head.as_ref())
            }
            Phase::Recovering if record.writer_id.is_none() && record.maintenance.is_none() => {
                ("base", record.base.as_ref())
            }
            _ => return Err(conflict()),
        };
        let head = head.ok_or_else(image::base_missing)?;
        let plan = sets
            .restore_plan_with_key(head, Some(key))
            .map_err(restore_error)?;
        let required = plan
            .exercise_bytes()
            .ok_or_else(|| mismatch("image exercise size overflow"))?;
        let volume = image::probe::volume(dir)?;
        if required > budget || required > volume.available_bytes || volume.available_inodes < 3 {
            return Err(restore_error(image::space_error(
                "insufficient scratch for two retained spools",
            )));
        }
        image::check_space(dir, required)?;
        let candidate = match trial {
            Some(Trial::Seed(input)) => {
                let (file, report) = input.check(&root, plan, &platform, volume)?;
                Some((file, "capacity_trial", report))
            }
            Some(Trial::Replacement { file, growth }) => {
                let report = check_replacement(dir, plan, &file, growth)?;
                Some((*file, "replacement_check", report))
            }
            None => None,
        };
        let scratch = Scratch {
            dir,
            budget,
            payload: required - cloud::RESTORE_SPACE_MARGIN,
            candidate: candidate.as_ref().map(|(file, _, _)| file),
        };
        if candidate.is_some() {
            scratch.check(scratch.payload, 3)?;
        }
        // Planning can block on archive reads. Consume live consent only
        // after the candidate fits, immediately before the first mutation.
        let pin = sets
            .pin_reader(
                &head.set_id,
                "encrypted image exercise",
                before_pin().map_err(restore_error)?,
            )
            .map_err(restore_error)?;
        let measured = exercise(sets, record, head, &pin.id, key, scratch, plan);
        if let Err(error) = sets.release_reader(&head.set_id, &pin.id) {
            return Err(fail(
                "maintenance_pin_release_failed",
                format!(
                    "cannot release pin {} on {}: {}",
                    pin.id, head.set_id, error.code
                ),
            ));
        }
        let mut report = measured?;
        if owner()?.as_ref() != Some(&initial_owner) || store.read().map_err(describe)? != *observed
        {
            return Err(conflict());
        }
        report["platform"] = json!(platform);
        report["authority_etag_sha256"] = json!(sha_hex(observed.etag.as_bytes()));
        report["owner_etag_sha256"] = json!(sha_hex(initial_owner.1.as_bytes()));
        report["source"] = json!(source);
        report["required_scratch_bytes"] = json!(required);
        report["scratch_limit_bytes"] = json!(budget);
        report["available_bytes"] = json!(volume.available_bytes);
        report["available_inodes"] = json!(volume.available_inodes);
        report["total_bytes"] = json!(volume.total_bytes);
        report["total_inodes"] = json!(volume.total_inodes);
        let file = candidate.map(|(file, field, evidence)| {
            report[field] = evidence;
            file
        });
        Ok((report, file))
    })();
    scratch.close().map_err(io("remove exercise scratch"))?;
    result
}

pub(super) struct Scratch<'a> {
    pub(super) dir: &'a Path,
    pub(super) budget: u64,
    pub(super) payload: u64,
    pub(super) candidate: Option<&'a image::capacity::CapacityFile>,
}

impl Scratch<'_> {
    // The margin absorbs allocation rounding and directory blocks in the
    // caller's budget. Keep it free on the filesystem even after both copies.
    fn check(&self, remaining: u64, inodes: u64) -> Result<image::capacity::Usage, String> {
        let usage = image::capacity::measure(self.dir)
            .map_err(|e| image::capacity_refusal("measure exercise scratch", &e, true))?;
        if let Some(file) = self.candidate
            && (usage
                .used
                .checked_add(remaining)
                .and_then(|n| n.checked_add(file.overhead_bytes))
                .is_none_or(|n| n > file.budget_bytes)
                || remaining
                    .checked_add(file.free_reserve_bytes)
                    .is_none_or(|n| n > usage.available_bytes))
        {
            return Err(restore_error(image::space_error(
                "the candidate budget or free reserve cannot cover the exercise",
            )));
        }
        if usage
            .used
            .checked_add(remaining)
            .is_none_or(|n| n > self.budget)
            || remaining
                .checked_add(cloud::RESTORE_SPACE_MARGIN)
                .is_none_or(|n| n > usage.available_bytes)
            || usage.available_inodes < inodes
        {
            return Err(restore_error(image::space_error(
                "insufficient scratch for the remaining encrypted image exercise",
            )));
        }
        Ok(usage)
    }
}

fn exercise(
    sets: &Sets,
    record: &Record,
    head: &HeadRef,
    pin: &str,
    key: &crate::EncryptionKey,
    scratch: Scratch<'_>,
    plan: RestorePlan,
) -> Result<Value, String> {
    let dir = scratch.dir;
    let pinned = sets
        .pinned_record(&head.set_id, pin)
        .map_err(restore_error)?;
    if pinned.manifest_sha256 != head.manifest_sha256
        || pinned.installation_id != record.installation_id
    {
        return Err(mismatch("the pinned archive does not match the authority"));
    }
    let start = freshness_clock::now();
    let observe = |phase: &str| {
        let elapsed = start
            .zip(freshness_clock::now())
            .and_then(|(start, now)| now.checked_sub(start))
            .and_then(|d| u64::try_from(d.as_micros()).ok());
        let mut point = image::probe::memory();
        point["phase"] = json!(phase);
        point["elapsed_us"] = json!(elapsed);
        point
    };
    let early = |phase, remaining, inodes| {
        let mut point = observe(phase);
        record_usage(&mut point, scratch.check(remaining, inodes)?);
        Ok::<_, String>(point)
    };
    let mut resources = vec![early("pinned", scratch.payload, 3)?];
    let fetched = sets
        .fetch_with_key(&head.set_id, pin, dir, plan.database, Some(key))
        .map_err(restore_error)?;
    check_fetched(&fetched, record, head)?;
    resources.push(early("fetched", scratch.payload - plan.database, 2)?);
    sets.restore_ha_head_with_key(&fetched, dir, head, Some(key))
        .map_err(restore_error)?;
    // Keep the post-replay observation separate from the verified open.
    // The exact remaining spool sizes are not known until verification.
    resources.push(early("replayed", 0, 2)?);
    let path = &fetched.database;
    let restored = facts(path, &record.lineage, Some(key))?;
    if restored.sequence != head.sequence || restored.bytes > plan.database + plan.segments {
        return Err(mismatch(
            "the replayed database differs from the archive plan",
        ));
    }
    let mut db = crate::Database::open_read_only_encrypted(path, key)
        .map_err(|e| fail("maintenance_database_invalid", e))?;
    let (digest, bytes) = db
        .maintenance_image()
        .map_err(|e| fail("maintenance_database_invalid", e))?;
    if digest != restored.sha256 || bytes != restored.bytes {
        return Err(mismatch(
            "the opened encrypted image changed after verification",
        ));
    }
    let mut samples = Vec::new();
    let mut capture = |phase: &str| {
        let disk = sample(&scratch, phase, samples.len() + 1, bytes)?;
        let mut point = observe(phase);
        for field in [
            "scratch_used_bytes",
            "scratch_used_inodes",
            "available_bytes",
            "available_inodes",
        ] {
            point[field] = disk[field].clone();
        }
        samples.push(disk);
        resources.push(point);
        Ok::<_, String>(())
    };
    capture("restored")?;
    for phase in ["first_spool", "retained_pair"] {
        ops::prepare_snapshot(&mut db).map_err(restore_error)?;
        let spool = Spool::new(dir, bytes).map_err(restore_error)?;
        let copied = ops::copy_retained(&mut db, &spool.path).map_err(restore_error)?;
        if copied.bytes != bytes || facts(&spool.path, &record.lineage, Some(key))? != restored {
            return Err(mismatch(
                "the snapshot spool differs from the encrypted image",
            ));
        }
        capture(phase)?;
    }
    db.close()
        .map_err(|e| fail("maintenance_database_invalid", e))?;
    image::check_space(dir, cloud::RESTORE_SPACE_MARGIN)?;
    if sets
        .pinned_record(&head.set_id, pin)
        .map_err(restore_error)?
        .manifest_sha256
        != head.manifest_sha256
    {
        return Err(mismatch("the archive changed during the exercise"));
    }
    Ok(json!({
        "schema":"vlite.encrypted-image-exercise/1", "qualified":false,
        "epoch":record.epoch, "revision":record.revision, "sequence":head.sequence,
        "archive_epoch":head.epoch, "writer_profile":record.writer_profile,
        "manifest_sha256":head.manifest_sha256, "index_sha256":head.index_sha256,
        "archived_policy_sha256":fetched.manifest.policy.sha256,
        "database_bytes":plan.database, "bundle_bytes":plan.bundle, "segment_bytes":plan.segments,
        "restored_bytes":bytes, "spool_bytes":bytes, "samples":samples,
        "resource_samples":resources
    }))
}

fn record_usage(point: &mut Value, usage: image::capacity::Usage) {
    point["scratch_used_bytes"] = json!(usage.used);
    point["scratch_used_inodes"] = json!(usage.used_inodes);
    point["available_bytes"] = json!(usage.available_bytes);
    point["available_inodes"] = json!(usage.available_inodes);
}

pub(super) fn sample(
    scratch: &Scratch<'_>,
    phase: &str,
    expected: usize,
    bytes: u64,
) -> Result<Value, String> {
    let dir = scratch.dir;
    let mut files = 0;
    for entry in std::fs::read_dir(dir).map_err(io("sample exercise directory"))? {
        let kind = entry
            .and_then(|e| e.file_type())
            .map_err(io("inspect exercise file"))?;
        if !kind.is_file() {
            return Err(mismatch("unexpected entry in the exercise directory"));
        }
        files += 1;
    }
    if files != expected {
        return Err(mismatch("unexpected exercise file count"));
    }
    let remaining = 3 - files as u64;
    let usage = scratch.check(remaining * bytes, remaining)?;
    // The native walk counts the private directory and each distinct file
    // once, so a hardlinked spool falls short. Injected readings carry none.
    if usage
        .used_inodes
        .is_some_and(|inodes| inodes != files as u64 + 1)
    {
        return Err(mismatch(
            "exercise files do not have distinct inodes in the measured scratch",
        ));
    }
    let allocated = cloud::work::allocated_under(dir).map_err(io("measure allocated bytes"))?;
    if allocated > usage.used {
        return Err(mismatch(
            "exercise file allocation exceeds measured scratch usage",
        ));
    }
    let mut point = json!({
        "phase":phase, "allocated_bytes":allocated, "files":files,
    });
    record_usage(&mut point, usage);
    Ok(point)
}
