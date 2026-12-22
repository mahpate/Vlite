//! Continuous log archive of a published baseline set and its exact
//! checkpoint replay (blob-pitr EPIC-PITR-001).
//!
//! A baseline is a published set whose database object is a byte copy of the
//! live file, so the live log continues it under the same lineage and file
//! header. Each archive checkpoint adds, under the baseline's own set
//! directory in the data container:
//!
//! - `objects/{sha256}` with the verified log segment (`VLSEG001`) that
//!   extends the previous checkpoint (or the baseline) by whole commits, and
//! - `objects/{sha256}` with the recovery bundle captured with that segment,
//!   bound to the checkpoint's chain hash instead of a database object;
//!
//! Legacy publication then replaces `archive.json` by ETag compare-and-swap.
//! HA publication instead creates an immutable index and commits its exact
//! hash through the writer authority head CAS; it never updates `archive.json`.
//! The committed index is the
//! only authority: a checkpoint exists only once the index names it, after
//! both objects were written and read back. The checkpoints form a
//! contiguous chain from the baseline sequence; each chain hash covers the
//! previous one, so a replay that verifies every hash up to the target
//! proves the exact segment sequence the archiver cut.
//!
//! Recovery targets are exact checkpoints only (`latest` or a checkpoint's
//! sequence): any other sequence or a time is refused, never rounded.
//! Objects live in the baseline set, so the set's pins, retention and sweep
//! cover the archive with the baseline it depends on.
use super::*;
use crate::server::authority::{
    AuthorityError, AuthorityStore, Claim, HeadRef, Observed, Phase, Record as AuthorityRecord,
};
use crate::server::writer_authority::image::note_engine_write;
use crate::{LogSegment, ReplicaFollower};

pub(in crate::server) const ARCHIVE_SCHEMA: &str = "vlite.cloud-backup-archive/1";
pub(in crate::server) const ROLE_SEGMENT: &str = "archive_segment";
pub(in crate::server) const ROLE_ARCHIVE_BUNDLE: &str = "archive_bundle";
/// Checkpoints one baseline can carry; the next baseline starts a new chain.
pub(in crate::server) const MAX_CHECKPOINTS: usize = 256;
/// Total segment bytes one baseline's archive can carry.
pub(in crate::server) const MAX_ARCHIVE_BYTES: u64 = 1 << 30;
/// Soft bound of one exported segment: a delta that does not fit in one
/// segment stops the chain (`pitr_delta_too_large`) rather than splitting a
/// checkpoint whose configuration was captured once.
pub(in crate::server) const MAX_SEGMENT_BYTES: usize = 64 << 20;
/// Frames replayed per follower apply (each apply replays the whole file).
const REPLAY_BATCH: usize = 64 << 20;

/// One archived recovery point: the database at exactly `sequence`, with
/// the configuration captured when its segment was cut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Checkpoint {
    pub sequence: u64,
    pub base_sequence: u64,
    pub segment_sha256: String,
    pub segment_bytes: u64,
    pub bundle_sha256: String,
    pub bundle_bytes: u64,
    pub chain_sha256: String,
    /// When the segment was cut (not the commit time of `sequence`).
    pub captured_unix_ms: u64,
}

/// `archive.json`: the authoritative list of a baseline's checkpoints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Index {
    pub schema: String,
    pub set_id: String,
    pub installation_id: String,
    pub source_lineage: String,
    /// SHA-256 of the file header every segment carries.
    pub header_sha256: String,
    pub baseline_sequence: u64,
    pub baseline_sha256: String,
    pub checkpoints: Vec<Checkpoint>,
}

/// The size `LogSegment::to_bytes` would produce, computed without copying
/// so an oversized segment is refused before it is serialized.
fn encoded_bytes(segment: &LogSegment) -> u64 {
    (segment.frames.len() as u64).saturating_add(segment_overhead(&segment.header))
}

/// VLSEG001 repeats the log header and adds its own fields and digest.
/// Only the frame bytes are appended to the follower.
fn segment_overhead(header: &[u8]) -> u64 {
    (header.len() as u64).saturating_add(84)
}

fn check_follower_capacity<'a>(
    mut bytes: u64,
    checkpoints: impl Iterator<Item = &'a Checkpoint>,
    header: &[u8],
    capacity_bytes: u64,
) -> Result<u64, ApiError> {
    let overhead = segment_overhead(header);
    for checkpoint in checkpoints {
        let frames = checkpoint
            .segment_bytes
            .checked_sub(overhead)
            .ok_or_else(|| corrupt("an archived segment is shorter than its header"))?;
        bytes = bytes
            .checked_add(frames)
            .ok_or_else(|| corrupt("the follower size overflowed"))?;
    }
    if bytes > capacity_bytes {
        return Err(conflict(
            "reader_capacity_exceeded",
            "the follower exceeds its capacity ceiling",
        ));
    }
    Ok(bytes)
}

fn check_follow_space(
    follower: &ReplicaFollower,
    path: &[Checkpoint],
    header_sha256: &str,
    capacity_bytes: u64,
) -> Result<(), ApiError> {
    let needed: u64 = path.iter().map(|c| c.segment_bytes).sum();
    let db = follower.db();
    if db.end.saturating_add(needed) > capacity_bytes {
        // Near the ceiling, verify the common header against the same hash
        // apply_segments enforces before discounting it from each segment.
        let _scan = db.lock_log_scan().map_err(internal)?;
        let header = crate::format::read_log_header_with(&mut &db.file, None, db.cipher.as_ref())
            .map_err(|_| corrupt("the follower header could not be verified"))?;
        if sha_hex(&header.raw) != header_sha256 {
            return Err(corrupt("the follower header differs from the archive"));
        }
        check_follower_capacity(db.end, path.iter(), &header.raw, capacity_bytes)?;
    }
    let dir = follower.path().parent().unwrap_or(FilePath::new("."));
    check_restore_space(free_bytes(dir), restore_space_needed(needed, 0))
}

/// Authenticate the exported bytes before uploading any of them, including the
/// first suffix (which has no earlier index to bind its header).
fn check_segment_profile(
    segment: &LogSegment,
    manifest: &Manifest,
    key: Option<&EncryptionKey>,
) -> Result<(), ApiError> {
    let bad = || {
        pitr(
            "pitr_source_diverged",
            "the segment does not match the HA archive profile",
        )
    };
    let mut header =
        crate::format::read_log_header(&mut std::io::Cursor::new(&segment.header), key)
            .map_err(|_| bad())?;
    if header.raw != segment.header || header.lineage != Some(segment.lineage) {
        return Err(bad());
    }
    if let Some(expected) = &manifest.database.header_sha256 {
        if sha_hex(&header.raw) != *expected {
            return Err(bad());
        }
        // next_frame authenticates every on-disk frame. Its offsets here are
        // relative to the suffix, not the primary file.
        let mut frames = std::io::Cursor::new(&segment.frames);
        header.length = segment.frames.len() as u64;
        let mut offset = 0;
        let mut sequence = segment.base_sequence;
        let timestamped = header.flags & crate::format::FLAG_TIMESTAMPS != 0;
        let mut pending_anchor = false;
        while offset < header.length {
            let frame = crate::format::next_frame(&mut frames, &header, offset)
                .map_err(|_| bad())?
                .ok_or_else(bad)?;
            if sequence.checked_add(1) != Some(frame.sequence) {
                return Err(bad());
            }
            if frame.operation == crate::format::OP_TIME_ANCHOR {
                if !timestamped || pending_anchor {
                    return Err(bad());
                }
                pending_anchor = true;
            } else {
                if timestamped != pending_anchor
                    || !crate::format::frame_allowed(header.version, header.flags, &frame.disk)
                {
                    return Err(bad());
                }
                sequence = frame.sequence;
                pending_anchor = false;
            }
            offset += frame.disk.len() as u64;
        }
        if pending_anchor || sequence != segment.last_sequence {
            return Err(bad());
        }
    }
    Ok(())
}

/// A replay target. Only exact archived checkpoints are supported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum ArchiveTarget {
    Latest,
    Sequence(u64),
}

impl ArchiveTarget {
    /// `latest` or a decimal sequence; times and anything else are refused.
    pub(in crate::server) fn parse(text: &str) -> Result<Self, String> {
        if text == "latest" {
            return Ok(Self::Latest);
        }
        // Only the canonical decimal spelling: no sign, padding or spaces.
        if let Ok(sequence) = text.parse::<u64>()
            && sequence.to_string() == text
        {
            return Ok(Self::Sequence(sequence));
        }
        Err("--archive-checkpoint must be latest or the exact sequence of an archived checkpoint; times and other sequences are not supported".into())
    }
}

/// A baseline's archive as read for appending.
pub(in crate::server) struct Archive {
    pub set_id: String,
    pub manifest: Manifest,
    database_sha256: String,
    index: Option<(Index, String)>,
}

impl Archive {
    pub(in crate::server) fn checkpoints(&self) -> &[Checkpoint] {
        self.index.as_ref().map_or(&[], |(i, _)| &i.checkpoints)
    }

    /// The sequence the next segment continues from.
    pub(in crate::server) fn next_base(&self) -> u64 {
        self.checkpoints()
            .last()
            .map_or(self.manifest.database.commits, |c| c.sequence)
    }

    fn chain_tip(&self) -> &str {
        self.checkpoints()
            .last()
            .map_or(&self.database_sha256, |c| &c.chain_sha256)
    }

    fn bytes(&self) -> u64 {
        self.checkpoints().iter().map(|c| c.segment_bytes).sum()
    }
}

/// A database replayed to an exact checkpoint.
pub(in crate::server) struct Replayed {
    pub checkpoint: Checkpoint,
    pub bundle: recovery_bundle::Bundle,
    pub segments: usize,
    pub verification: maintenance::Verification,
}

pub(in crate::server) fn pitr(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

/// Chain hash of a checkpoint: binds the previous hash (the baseline
/// database object for the first one), the segment and its sequence.
fn chain(previous: &str, segment_sha256: &str, sequence: u64) -> String {
    sha_hex(format!("{ARCHIVE_SCHEMA}\n{previous}\n{segment_sha256}\n{sequence}").as_bytes())
}

/// The recovery bundle of a checkpoint must name its chain hash, the
/// baseline's lineage, installation and admitted policy.
fn check_bundle(
    bundle: &recovery_bundle::Bundle,
    manifest: &Manifest,
    chain_sha256: &str,
) -> Result<(), ApiError> {
    if bundle.installation_id != manifest.installation_id
        || bundle.source_lineage != manifest.source_lineage
        || bundle.database_sha256 != chain_sha256
        || bundle.policy != manifest.policy
    {
        return Err(corrupt(
            "the checkpoint recovery bundle belongs to another capture",
        ));
    }
    Ok(())
}

impl Index {
    /// Checks identity against the baseline and the whole chain.
    fn check(
        &self,
        set_id: &str,
        manifest: &Manifest,
        database_sha256: &str,
    ) -> Result<(), ApiError> {
        let bad = || corrupt("the archive index is invalid or belongs to another baseline");
        if self.schema != ARCHIVE_SCHEMA
            || self.set_id != set_id
            || self.installation_id != manifest.installation_id
            || Some(&self.source_lineage) != manifest.source_lineage.as_ref()
            || self.baseline_sequence != manifest.database.commits
            || self.baseline_sha256 != database_sha256
            || !is_sha256(&self.header_sha256)
            || self.checkpoints.is_empty()
            || self.checkpoints.len() > MAX_CHECKPOINTS
        {
            return Err(bad());
        }
        let (mut base, mut tip, mut total) = (self.baseline_sequence, database_sha256, 0u64);
        for c in &self.checkpoints {
            total = total.saturating_add(c.segment_bytes);
            if c.base_sequence != base
                || c.sequence <= base
                || !is_sha256(&c.segment_sha256)
                || !is_sha256(&c.bundle_sha256)
                || c.bundle_bytes > recovery_bundle::MAX_BYTES
                || c.chain_sha256 != chain(tip, &c.segment_sha256, c.sequence)
                || total > MAX_ARCHIVE_BYTES
            {
                return Err(bad());
            }
            base = c.sequence;
            tip = &c.chain_sha256;
        }
        Ok(())
    }
}

pub(in crate::server) const HA_INDEX_SCHEMA: &str = "vlite.cloud-backup-ha-archive/1";
pub(in crate::server) const HA_CHECKPOINT_SCHEMA: &str = "vlite.cloud-backup-ha-checkpoint/1";
const HA_CHAIN_DOMAIN: &str = "vlite.cloud-backup-ha-chain/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct HaCheckpoint {
    pub schema: String,
    pub authority: HaIdentity,
    pub checkpoint: Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct HaIndex {
    pub schema: String,
    pub authority: HaIdentity,
    pub prior_head_sha256: String,
    pub prior_head: HeadRef,
    pub set_id: String,
    pub installation_id: String,
    pub header_sha256: String,
    pub baseline_sequence: u64,
    pub baseline_sha256: String,
    pub checkpoints: Vec<HaCheckpoint>,
}

#[derive(Debug)]
pub(in crate::server) struct HaArchive {
    pub set_id: String,
    pub manifest: HaManifest,
    pub head: HeadRef,
    opened_binding: String,
    database_sha256: String,
    index: Option<HaIndex>,
}

/// The authenticated sizes an exact-base restore works with
/// ([`Sets::restore_plan_with_key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) struct RestorePlan {
    pub database: u64,
    pub bundle: u64,
    /// The archived segments a replay to the head applies; 0 at a baseline.
    pub segments: u64,
}

impl RestorePlan {
    /// The peak space of the restore: the downloaded database and its
    /// replay growth as a restore's two copies, the bundle and the margin.
    pub(in crate::server) fn needed(&self) -> u64 {
        restore_space_needed(self.database.saturating_add(self.segments), self.bundle)
    }

    /// The non-serving exercise retains one more complete spool alongside
    /// the restore's two copies. This is not a writer capacity reservation.
    pub(in crate::server) fn exercise_bytes(&self) -> Option<u64> {
        self.needed()
            .checked_add(self.database)?
            .checked_add(self.segments)
    }
}

impl HaArchive {
    /// An initial follower must fit the entire installed head. The seed's
    /// authenticated header is reusable only for this unchanged log.
    pub(in crate::server) fn check_initial_follower(
        &self,
        header: &[u8],
        capacity_bytes: u64,
        replica_bytes: u64,
    ) -> Result<(), ApiError> {
        let manifest = &self.manifest.manifest;
        let plan = self.restore_plan()?;
        if plan.database != manifest.database.bytes
            || manifest.database.header_sha256.as_ref() != Some(&sha_hex(header))
        {
            return Err(corrupt(
                "the installed database size or encrypted header differs",
            ));
        }
        let copy = check_follower_capacity(
            plan.database,
            self.checkpoints().iter().map(|entry| &entry.checkpoint),
            header,
            capacity_bytes,
        )?;
        // Replay budgets encoded segments with the baseline already on disk.
        // Standby duplicates the finished file. Overflow exceeds every tier.
        let download = restore_space_needed(plan.database, plan.bundle);
        let replay = plan
            .database
            .saturating_add(restore_space_needed(plan.segments, 0));
        let duplicate = restore_space_needed(copy, 0);
        let needed = download.max(replay).max(duplicate);
        if needed > replica_bytes {
            return Err(conflict(
                "reader_storage_insufficient",
                format!(
                    "initial reader enrollment needs {needed} bytes; the Consumption replica allows {replica_bytes}"
                ),
            ));
        }
        Ok(())
    }

    /// What restoring exactly this opened head needs, from its authenticated
    /// metadata only (DD-009 S2, decision 24).
    pub(in crate::server) fn restore_plan(&self) -> Result<RestorePlan, ApiError> {
        let manifest = &self.manifest;
        let (database, bundle) =
            manifest.entries(&self.set_id, &manifest.manifest.installation_id)?;
        Ok(RestorePlan {
            database: database.bytes,
            bundle: bundle.bytes,
            segments: self.checkpoints().iter().fold(0, |bytes, c| {
                bytes.saturating_add(c.checkpoint.segment_bytes)
            }),
        })
    }

    /// A checkpoint retains the baseline bundle and every earlier encoded
    /// segment. The frame ledger alone does not count the segment wrappers.
    pub(in crate::server) fn checkpoint_plan(
        &self,
        segment: &LogSegment,
    ) -> Result<RestorePlan, ApiError> {
        let mut plan = self.restore_plan()?;
        plan.segments = plan
            .segments
            .checked_add(encoded_bytes(segment))
            .ok_or_else(|| corrupt("the HA replay size overflowed"))?;
        Ok(plan)
    }

    // The parsed manifest and head are accessible to callers. An append must
    // still use the pair verified at open, including its encryption profile.
    fn binding(head: &HeadRef, manifest: &HaManifest) -> Result<String, ApiError> {
        Ok(sha_hex(&encode(&(head, manifest))?))
    }

    pub(in crate::server) fn checkpoints(&self) -> &[HaCheckpoint] {
        self.index.as_ref().map_or(&[], |i| &i.checkpoints)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn next_base(&self) -> u64 {
        self.head.sequence
    }

    fn check_fetched(&self, fetched: &Fetched) -> Result<(String, u64), ApiError> {
        let mismatch = || corrupt("the downloaded baseline differs from the HA head");
        if fetched.record.set_id != self.head.set_id
            || fetched.record.manifest_sha256 != self.head.manifest_sha256
            || fetched.manifest != self.manifest.manifest
            || fetched.ha.as_ref() != Some(&self.manifest.authority)
        {
            return Err(mismatch());
        }
        let actual = hash_file(&fetched.database).map_err(internal)?;
        if actual.0 != self.database_sha256 {
            return Err(mismatch());
        }
        Ok(actual)
    }
}

/// Keep fencing and the full conflicting observation available to the caller.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub(in crate::server) enum HaArchiveError {
    Authority(AuthorityError),
    Api(ApiError),
}

impl From<AuthorityError> for HaArchiveError {
    fn from(error: AuthorityError) -> Self {
        Self::Authority(error)
    }
}

impl From<ApiError> for HaArchiveError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl From<HaArchiveError> for ApiError {
    fn from(error: HaArchiveError) -> Self {
        match error {
            HaArchiveError::Authority(error) => ha_authority_error(error),
            HaArchiveError::Api(error) => error,
        }
    }
}

/// Canonical digest of the complete prior authority head, including its index.
pub(in crate::server) fn ha_head_digest(head: &HeadRef) -> Result<String, ApiError> {
    Ok(sha_hex(&encode(head)?))
}

fn ha_chain(
    previous: &str,
    identity: &HaIdentity,
    base_sequence: u64,
    sequence: u64,
    segment_sha256: &str,
) -> String {
    // Length-prefix the variable fields; no identity spelling can alias a boundary.
    let mut bytes = HA_CHAIN_DOMAIN.as_bytes().to_vec();
    for field in [previous, &identity.writer_id, segment_sha256] {
        bytes.extend_from_slice(&(field.len() as u64).to_be_bytes());
        bytes.extend_from_slice(field.as_bytes());
    }
    bytes.extend_from_slice(&identity.epoch.to_be_bytes());
    bytes.extend_from_slice(&base_sequence.to_be_bytes());
    bytes.extend_from_slice(&sequence.to_be_bytes());
    sha_hex(&bytes)
}

impl HaIndex {
    pub(in crate::server) fn check(
        &self,
        set_id: &str,
        manifest: &HaManifest,
        head: &HeadRef,
    ) -> Result<(), ApiError> {
        manifest.check()?;
        let baseline = &manifest.manifest;
        let database = manifest.entries(set_id, &baseline.installation_id)?.0;
        check_database_size(database.bytes)?;
        let bad = || corrupt("the HA archive index is invalid or belongs to another baseline");
        if self.schema != HA_INDEX_SCHEMA
            || self.authority != manifest.authority
            || self.set_id != set_id
            || self.installation_id != baseline.installation_id
            || self.baseline_sequence != baseline.database.commits
            || self.baseline_sha256 != database.sha256
            || !is_sha256(&self.header_sha256)
            || baseline
                .database
                .header_sha256
                .as_ref()
                .is_some_and(|sha| sha != &self.header_sha256)
            || self.checkpoints.is_empty()
            || self.checkpoints.len() > MAX_CHECKPOINTS
            || head.epoch != self.authority.epoch
            || head.set_id != set_id
            || !is_sha256(&head.manifest_sha256)
            || !head.index_sha256.as_deref().is_some_and(is_sha256)
            || self.prior_head_sha256 != ha_head_digest(&self.prior_head)?
            || self.prior_head.epoch != head.epoch
            || self.prior_head.set_id != head.set_id
            || self.prior_head.manifest_sha256 != head.manifest_sha256
        {
            return Err(bad());
        }
        let (mut base, mut tip, mut total, mut epoch) = (
            self.baseline_sequence,
            self.baseline_sha256.as_str(),
            0u64,
            manifest.authority.epoch,
        );
        for (n, entry) in self.checkpoints.iter().enumerate() {
            let c = &entry.checkpoint;
            total = total.saturating_add(c.segment_bytes);
            if entry.schema != HA_CHECKPOINT_SCHEMA
                || entry.authority.epoch < epoch
                || entry.authority != manifest.authority
                || c.base_sequence != base
                || c.sequence <= base
                || !is_sha256(&c.segment_sha256)
                || !is_sha256(&c.bundle_sha256)
                || c.segment_bytes == 0
                || c.segment_bytes > MAX_SEGMENT_BYTES as u64
                || c.bundle_bytes == 0
                || c.bundle_bytes > recovery_bundle::MAX_BYTES
                || c.chain_sha256
                    != ha_chain(tip, &entry.authority, base, c.sequence, &c.segment_sha256)
                || total > MAX_ARCHIVE_BYTES
            {
                return Err(bad());
            }
            if n + 1 == self.checkpoints.len()
                && (self.prior_head.sequence != base
                    || self.prior_head.chain_sha256 != tip
                    || (n == 0 && self.prior_head.index_sha256.is_some())
                    || (n > 0
                        && !self
                            .prior_head
                            .index_sha256
                            .as_deref()
                            .is_some_and(is_sha256)))
            {
                return Err(bad());
            }
            base = c.sequence;
            tip = &c.chain_sha256;
            epoch = entry.authority.epoch;
        }
        if head.sequence != base || head.chain_sha256 != tip {
            return Err(bad());
        }
        Ok(())
    }
}

pub(in crate::server) fn parse_ha_index(bytes: &[u8]) -> Result<HaIndex, ApiError> {
    if bytes.len() as u64 > META_MAX {
        return Err(corrupt("the HA archive index is too large"));
    }
    let index: HaIndex = decode("HA archive index", bytes)?;
    if index.schema != HA_INDEX_SCHEMA {
        return Err(corrupt("unsupported HA archive index schema"));
    }
    Ok(index)
}

#[allow(clippy::result_large_err)]
impl Sets {
    /// Opens only the exact immutable index named by `head`; never archive.json.
    /// This also supports an explicitly selected frozen head for recovery.
    pub(in crate::server) fn open_archive_ha_at(
        &self,
        head: &HeadRef,
    ) -> Result<HaArchive, ApiError> {
        if !valid_set_id(&head.set_id)
            || head.epoch == 0
            || !is_sha256(&head.manifest_sha256)
            || !is_sha256(&head.chain_sha256)
            || head
                .index_sha256
                .as_deref()
                .is_some_and(|sha| !is_sha256(sha))
        {
            return Err(corrupt("the HA archive head is invalid"));
        }
        let id = &head.set_id;
        let key = self.record_key(id);
        let blob = self.meta.get(&key, META_MAX).map_err(missing_object)?;
        let record = decode_record(&key, &blob.bytes, id)?;
        if record.state != SetState::Published || record.manifest_sha256 != head.manifest_sha256 {
            return Err(corrupt("the HA head does not name a published baseline"));
        }
        let blob = self
            .data
            .get(&self.manifest_key(id), META_MAX)
            .map_err(missing_object)?;
        if sha_hex(&blob.bytes) != head.manifest_sha256 {
            return Err(corrupt("the HA manifest does not match the authority head"));
        }
        let manifest = parse_ha_manifest(&blob.bytes)?;
        if manifest.authority.epoch != head.epoch {
            return Err(corrupt(
                "the HA manifest epoch differs from the authority head",
            ));
        }
        let (database, bundle) = manifest.entries(id, &record.installation_id)?;
        check_database_size(database.bytes)?;
        if bundle.bytes > recovery_bundle::MAX_BYTES {
            return Err(corrupt("the HA baseline recovery bundle is too large"));
        }
        let database_sha256 = database.sha256.clone();
        let index = match &head.index_sha256 {
            Some(sha) => {
                let blob = self
                    .data
                    .get(&self.object_key(id, sha), META_MAX)
                    .map_err(missing_object)?;
                if sha_hex(&blob.bytes) != *sha {
                    return Err(corrupt("the HA index does not match the authority head"));
                }
                let index = parse_ha_index(&blob.bytes)?;
                index.check(id, &manifest, head)?;
                Some(index)
            }
            None => {
                if head.sequence != manifest.manifest.database.commits
                    || head.chain_sha256 != database_sha256
                {
                    return Err(corrupt("the HA head does not match its baseline"));
                }
                None
            }
        };
        Ok(HaArchive {
            set_id: id.clone(),
            opened_binding: HaArchive::binding(head, &manifest)?,
            manifest,
            head: head.clone(),
            database_sha256,
            index,
        })
    }

    /// Unlike a restore, a serving observation must name the current writer,
    /// not merely a valid archive at the same epoch.
    pub(in crate::server) fn installed_archive(
        &self,
        record: &AuthorityRecord,
    ) -> Result<HaArchive, ApiError> {
        record.validate()?;
        if record.phase != Phase::Serving {
            return Err(AuthorityError::Invalid.into());
        }
        let head = record.head.as_ref().ok_or(AuthorityError::Invalid)?;
        let archive = self.open_archive_ha_at(head)?;
        archive.manifest.check_authority(record)?;
        if !archive.manifest.manifest.encrypted {
            return Err(corrupt("the installed writer archive is not encrypted"));
        }
        Ok(archive)
    }

    pub(in crate::server) fn installed_manifest(
        &self,
        record: &AuthorityRecord,
    ) -> Result<String, ApiError> {
        Ok(self.installed_archive(record)?.head.manifest_sha256)
    }

    /// DD-009 S2 (decision 24): what restoring exactly `head` needs, from
    /// its authenticated metadata only (record, manifest and HA index), with
    /// no pin and no payload read.
    #[cfg(test)]
    pub(in crate::server) fn restore_plan(&self, head: &HeadRef) -> Result<RestorePlan, ApiError> {
        self.open_archive_ha_at(head)?.restore_plan()
    }

    /// Plan an exact-base restore that holds `key` (`None`:
    /// keyless). The same opened manifest first refuses an encryption
    /// profile the restore's download would refuse (`require_key`), so the
    /// refusal comes before any capacity, pin or payload effect (decision
    /// 24(e)).
    pub(in crate::server) fn restore_plan_with_key(
        &self,
        head: &HeadRef,
        key: Option<&EncryptionKey>,
    ) -> Result<RestorePlan, ApiError> {
        let archive = self.open_archive_ha_at(head)?;
        archive.manifest.manifest.require_key(key)?;
        archive.restore_plan()
    }

    /// Independently restores the current encrypted full baseline for maintenance.
    /// The caller still owns the authority CAS and comparison with the drained image.
    pub(in crate::server) fn verify_maintenance_baseline(
        &self,
        authority: &AuthorityRecord,
        head: &HeadRef,
        key: &EncryptionKey,
        scratch_parent: &FilePath,
        capacity_bytes: u64,
        now: u64,
    ) -> Result<(String, u64), ApiError> {
        authority.validate()?;
        if authority.phase != Phase::Serving || authority.head.as_ref() != Some(head) {
            return Err(AuthorityError::Invalid.into());
        }
        if head.index_sha256.is_some() {
            return Err(conflict(
                "maintenance_full_baseline_required",
                "maintenance requires a full baseline without a checkpoint index",
            ));
        }

        let id = &head.set_id;
        let pin = self.pin_reader(id, "maintenance baseline verification", now)?;
        let result: Result<_, ApiError> = (|| {
            let archive = self.open_archive_ha_at(head)?;
            archive.manifest.check_authority(authority)?;
            archive.manifest.manifest.require_key(Some(key))?;
            let (database, _) = archive.manifest.entries(id, &authority.installation_id)?;
            let record = self.pinned_record(id, &pin.id)?;
            if record.manifest_sha256 != head.manifest_sha256 {
                return Err(corrupt(
                    "the pinned set no longer matches the authority head",
                ));
            }
            let dir = private_dir(scratch_parent, "maintenance-baseline-").map_err(internal)?;
            let fetched = self.fetch_published_with_key(
                record,
                dir.path(),
                capacity_bytes,
                work::Space::Legacy,
                Some(key),
            )?;
            // The keyed fetch verified the sequence, lineage and absence of a
            // tail against the manifest; hash the restored file itself for evidence.
            let actual = archive.check_fetched(&fetched)?;
            if actual.1 != database.bytes {
                return Err(corrupt(
                    "the restored baseline size differs from the manifest",
                ));
            }
            dir.close().map_err(internal)?;
            Ok(actual)
        })();
        let released = self.release_reader(id, &pin.id);
        match result {
            Ok(evidence) => released.map(|()| evidence),
            Err(error) => {
                if let Err(release) = released {
                    crate::server::logs::stderr(
                        "error",
                        "cloud_backup",
                        serde_json::json!({"event": "maintenance_baseline_pin_release_failed",
                            "set": id, "pin": pin.id, "cause": error.code, "code": release.code})
                        .to_string(),
                    );
                }
                Err(error)
            }
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn open_archive_ha(
        &self,
        authority: &AuthorityStore,
        claim: &Claim,
    ) -> Result<HaArchive, HaArchiveError> {
        let observed = authority.verify_writer(claim)?;
        if observed.record.phase != Phase::Serving {
            return Err(AuthorityError::Invalid.into());
        }
        let head = observed
            .record
            .head
            .as_ref()
            .ok_or(AuthorityError::Invalid)?;
        let archive = self.open_archive_ha_at(head)?;
        Self::check_archive_authority(&archive, &observed)?;
        Ok(archive)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn check_archive_authority(
        archive: &HaArchive,
        observed: &Observed,
    ) -> Result<(), HaArchiveError> {
        let identity = &archive.manifest.authority;
        if observed.record.phase != Phase::Serving {
            return Err(AuthorityError::Invalid.into());
        }
        if observed.record.head.as_ref() != Some(&archive.head) {
            return Err(AuthorityError::HeadMoved(observed.clone()).into());
        }
        if HaArchive::binding(&archive.head, &archive.manifest)? != archive.opened_binding {
            return Err(corrupt("the opened HA head or manifest changed").into());
        }
        if observed.record.writer_id.as_deref() != Some(&identity.writer_id)
            || observed.record.epoch != identity.epoch
            || observed.record.scope_id != identity.scope_id
            || observed.record.lineage != identity.lineage
            || observed.record.installation_id != archive.manifest.manifest.installation_id
        {
            return Err(AuthorityError::Invalid.into());
        }
        Ok(())
    }

    /// Appends one checkpoint to an HA archive. A `Sets` with an attempt's
    /// port registers its segment, bundle and index uploads before its first
    /// write and settles them after it ends, whatever its outcome (DD-009 S6
    /// slice B2).
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn append_checkpoint_ha(
        &self,
        archive: &HaArchive,
        segment: &LogSegment,
        bundle: &dyn Fn(&str) -> Result<Vec<u8>, ApiError>,
        now: u64,
        authorize: Authorize<'_>,
        authority: &AuthorityStore,
        claim: &Claim,
    ) -> Result<HaCheckpoint, HaArchiveError> {
        self.append_checkpoint_ha_with_key(
            archive, segment, bundle, now, authorize, authority, claim, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::server) fn append_checkpoint_ha_with_key(
        &self,
        archive: &HaArchive,
        segment: &LogSegment,
        bundle: &dyn Fn(&str) -> Result<Vec<u8>, ApiError>,
        now: u64,
        authorize: Authorize<'_>,
        authority: &AuthorityStore,
        claim: &Claim,
        key: Option<&EncryptionKey>,
    ) -> Result<HaCheckpoint, HaArchiveError> {
        let mut step = work::Step::new(self.work.clone());
        let appended = self.append_checkpoint_ha_step(
            archive, segment, bundle, now, authorize, authority, claim, key, &mut step,
        );
        step.settle(match &appended {
            Ok(_) => work::Ended::Advanced,
            Err(HaArchiveError::Authority(AuthorityError::Unresolved)) => work::Ended::Unresolved,
            Err(_) => work::Ended::Failed,
        });
        appended
    }

    #[allow(clippy::too_many_arguments)]
    fn append_checkpoint_ha_step(
        &self,
        archive: &HaArchive,
        segment: &LogSegment,
        bundle: &dyn Fn(&str) -> Result<Vec<u8>, ApiError>,
        now: u64,
        authorize: Authorize<'_>,
        authority: &AuthorityStore,
        claim: &Claim,
        key: Option<&EncryptionKey>,
        step: &mut work::Step,
    ) -> Result<HaCheckpoint, HaArchiveError> {
        let observed = authority.verify_writer(claim)?;
        Self::check_archive_authority(archive, &observed)?;
        let id = &archive.set_id;
        let manifest = &archive.manifest.manifest;
        let identity = &archive.manifest.authority;
        manifest.require_key(key)?;
        if archive.head.set_id != *id {
            return Err(corrupt("the HA archive set differs from its head").into());
        }
        if Some(lineage_hex(segment.lineage)) != manifest.source_lineage
            || segment.base_sequence != archive.next_base()
            || segment.last_sequence > segment.head_sequence
            || archive
                .index
                .as_ref()
                .is_some_and(|i| i.header_sha256 != sha_hex(&segment.header))
        {
            return Err(pitr(
                "pitr_source_diverged",
                "the segment does not continue the HA archive",
            )
            .into());
        }
        if segment.last_sequence < segment.head_sequence {
            return Err(pitr(
                "pitr_delta_too_large",
                "the commits exceed one archive segment",
            )
            .into());
        }
        if segment.is_empty() || segment.last_sequence < segment.base_sequence {
            return Err(internal("an empty or reversed segment is not a checkpoint").into());
        }
        if archive.checkpoints().len() >= MAX_CHECKPOINTS {
            return Err(pitr(
                "pitr_archive_full",
                "the HA archive reached its checkpoint limit",
            )
            .into());
        }
        let bytes = encoded_bytes(segment);
        if bytes > MAX_SEGMENT_BYTES as u64 {
            return Err(pitr(
                "pitr_delta_too_large",
                "the HA segment exceeds its size limit",
            )
            .into());
        }
        let total: u64 = archive
            .checkpoints()
            .iter()
            .map(|c| c.checkpoint.segment_bytes)
            .sum();
        if total.saturating_add(bytes) > MAX_ARCHIVE_BYTES {
            return Err(pitr("pitr_archive_full", "the HA archive reached its size limit").into());
        }
        check_segment_profile(segment, manifest, key)?;
        let segment_upload = Upload::bytes(ROLE_SEGMENT, segment.to_bytes());
        let chain_sha256 = ha_chain(
            &archive.head.chain_sha256,
            identity,
            segment.base_sequence,
            segment.last_sequence,
            &segment_upload.sha256,
        );
        let bundle_bytes = bundle(&chain_sha256)?;
        let parsed = recovery_bundle::parse(&bundle_bytes).map_err(internal)?;
        check_bundle(&parsed, manifest, &chain_sha256)
            .map_err(|_| internal("the checkpoint bundle does not match its baseline"))?;
        let bundle_upload = Upload::bytes(ROLE_ARCHIVE_BUNDLE, bundle_bytes);
        let checkpoint = HaCheckpoint {
            schema: HA_CHECKPOINT_SCHEMA.into(),
            authority: identity.clone(),
            checkpoint: Checkpoint {
                sequence: segment.last_sequence,
                base_sequence: segment.base_sequence,
                segment_sha256: segment_upload.sha256.clone(),
                segment_bytes: segment_upload.bytes,
                bundle_sha256: bundle_upload.sha256.clone(),
                bundle_bytes: bundle_upload.bytes,
                chain_sha256,
                captured_unix_ms: now,
            },
        };
        let mut next = HaIndex {
            schema: HA_INDEX_SCHEMA.into(),
            authority: identity.clone(),
            prior_head_sha256: ha_head_digest(&archive.head)?,
            prior_head: archive.head.clone(),
            set_id: id.clone(),
            installation_id: manifest.installation_id.clone(),
            header_sha256: sha_hex(&segment.header),
            baseline_sequence: manifest.database.commits,
            baseline_sha256: archive.database_sha256.clone(),
            checkpoints: archive.checkpoints().to_vec(),
        };
        next.checkpoints.push(checkpoint.clone());
        let index_bytes = encode(&next)?;
        if index_bytes.len() as u64 > META_MAX {
            return Err(pitr(
                "pitr_archive_full",
                "the HA archive index exceeds its metadata limit",
            )
            .into());
        }
        let index_upload = Upload::bytes("ha_archive_index", index_bytes);
        let head = HeadRef {
            epoch: claim.epoch,
            set_id: id.clone(),
            manifest_sha256: archive.head.manifest_sha256.clone(),
            index_sha256: Some(index_upload.sha256.clone()),
            sequence: checkpoint.checkpoint.sequence,
            chain_sha256: checkpoint.checkpoint.chain_sha256.clone(),
        };
        next.check(id, &archive.manifest, &head)?;
        // DD-009 S6 slice B2: every data-store object this step can create,
        // registered before its first write.
        step.register(|| work::UploadBatch {
            set_id: id.clone(),
            kind: work::UploadKind::Checkpoint,
            objects: [&segment_upload, &bundle_upload, &index_upload]
                .into_iter()
                .map(|upload| work::UploadEntry {
                    name: self.object_key(id, &upload.sha256),
                    role: upload.role,
                    sha256: upload.sha256.clone(),
                    bytes: upload.bytes,
                })
                .collect(),
        })?;
        authorize()?;
        for upload in [&segment_upload, &bundle_upload, &index_upload] {
            self.upload(id, upload)?;
            step.confirm(self.object_key(id, &upload.sha256));
        }
        // DD-009 D-S8-1: the payload is uploaded and the head has not moved.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        crate::server::writer_fence::barrier_site::reach(
            crate::server::writer_authority::barrier::Barrier::AfterUploadBeforeResponse,
        );
        self.open_archive_ha_at(&archive.head)?;
        authorize()?;
        // DD-009 D-S8-1: immediately before the conditional head write, which
        // uses the observation captured before the uploads.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        crate::server::writer_fence::barrier_site::reach(
            crate::server::writer_authority::barrier::Barrier::BeforeHeadCas,
        );
        // Never retry with a successor ETag. AuthorityStore reconciles Unknown
        // only against its exact intended bytes, retaining typed CAS failures.
        step.head_cas(&head);
        authority.advance_head(claim, &observed, head)?;
        Ok(checkpoint)
    }
}

impl Sets {
    fn archive_key(&self, id: &str) -> String {
        format!("{}archive.json", self.set_dir(id))
    }

    /// The published baseline, its manifest and its current archive.
    pub(in crate::server) fn open_archive(&self, id: &str) -> Result<Archive, ApiError> {
        let missing = || {
            pitr(
                "pitr_baseline_missing",
                "the baseline set is not published in the configured target; the next snapshot publishes a new baseline",
            )
        };
        let key = self.record_key(id);
        let record = match self.meta.get(&key, META_MAX) {
            Ok(blob) => decode_record(&key, &blob.bytes, id)?,
            Err(StoreError::NotFound) => return Err(missing()),
            Err(e) => return Err(e.into()),
        };
        if record.state != SetState::Published {
            return Err(missing());
        }
        let blob = self
            .data
            .get(&self.manifest_key(id), META_MAX)
            .map_err(|e| match e {
                StoreError::NotFound => corrupt("a published set object is missing"),
                e => e.into(),
            })?;
        if sha_hex(&blob.bytes) != record.manifest_sha256 {
            return Err(corrupt("the manifest does not match the published record"));
        }
        let manifest = parse_manifest(&blob.bytes)?;
        let database_sha256 = manifest
            .check(id, &record.installation_id)?
            .0
            .sha256
            .clone();
        if manifest.source_lineage.is_none() {
            return Err(pitr(
                "pitr_baseline_unsupported",
                "the baseline database has no lineage; it cannot anchor a log archive",
            ));
        }
        let key = self.archive_key(id);
        let index = match self.data.get(&key, META_MAX) {
            Ok(blob) => {
                let index: Index = decode(&key, &blob.bytes)?;
                index.check(id, &manifest, &database_sha256)?;
                Some((index, blob.etag))
            }
            Err(StoreError::NotFound) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(Archive {
            set_id: id.into(),
            manifest,
            database_sha256,
            index,
        })
    }

    /// Publishes one checkpoint after `archive`: verifies that `segment`
    /// continues it, uploads and reads back the segment and the bundle that
    /// `bundle` builds for the checkpoint's chain hash, rechecks that the
    /// baseline is still published, then commits the index by CAS. An
    /// ambiguous commit is accepted only when the index now holds exactly
    /// this checkpoint.
    pub(in crate::server) fn append_checkpoint(
        &self,
        archive: &Archive,
        segment: &LogSegment,
        bundle: &dyn Fn(&str) -> Result<Vec<u8>, ApiError>,
        now: u64,
        authorize: Authorize<'_>,
    ) -> Result<Checkpoint, ApiError> {
        let id = &archive.set_id;
        let manifest = &archive.manifest;
        let diverged = |what: &str| {
            pitr(
                "pitr_source_diverged",
                format!("{what}; archiving stops until the next baseline snapshot"),
            )
        };
        if Some(lineage_hex(segment.lineage)) != manifest.source_lineage {
            return Err(diverged(
                "the live database lineage differs from the baseline",
            ));
        }
        if segment.base_sequence != archive.next_base() {
            return Err(diverged("the segment does not continue the archive"));
        }
        if segment.last_sequence < segment.head_sequence {
            return Err(pitr(
                "pitr_delta_too_large",
                "the commits since the last checkpoint exceed one archive segment; shorten the archive interval (archiving resumes after the next baseline snapshot)",
            ));
        }
        if segment.is_empty() {
            return Err(internal("an empty segment is not a checkpoint"));
        }
        let header_sha256 = sha_hex(&segment.header);
        if let Some((index, _)) = &archive.index
            && index.header_sha256 != header_sha256
        {
            return Err(diverged(
                "the live database header differs from the archive",
            ));
        }
        if archive.checkpoints().len() >= MAX_CHECKPOINTS {
            return Err(pitr(
                "pitr_archive_full",
                "the baseline's archive holds the maximum number of checkpoints; the next baseline snapshot starts a new archive",
            ));
        }
        if encoded_bytes(segment) > MAX_SEGMENT_BYTES as u64 {
            return Err(pitr(
                "pitr_delta_too_large",
                "the commits since the last checkpoint exceed the 64 MiB segment limit; shorten the archive interval (archiving resumes after the next baseline snapshot)",
            ));
        }
        let data = segment.to_bytes();
        if archive.bytes().saturating_add(data.len() as u64) > MAX_ARCHIVE_BYTES {
            return Err(pitr(
                "pitr_archive_full",
                "the baseline's archive reached its size limit; the next baseline snapshot starts a new archive",
            ));
        }
        let segment_upload = Upload::bytes(ROLE_SEGMENT, data);
        let chain_sha256 = chain(
            archive.chain_tip(),
            &segment_upload.sha256,
            segment.last_sequence,
        );
        let bundle_bytes = bundle(&chain_sha256)?;
        let parsed = recovery_bundle::parse(&bundle_bytes).map_err(internal)?;
        check_bundle(&parsed, manifest, &chain_sha256)
            .map_err(|_| internal("the checkpoint bundle does not match its baseline"))?;
        let bundle_upload = Upload::bytes(ROLE_ARCHIVE_BUNDLE, bundle_bytes);
        let checkpoint = Checkpoint {
            sequence: segment.last_sequence,
            base_sequence: segment.base_sequence,
            segment_sha256: segment_upload.sha256.clone(),
            segment_bytes: segment_upload.bytes,
            bundle_sha256: bundle_upload.sha256.clone(),
            bundle_bytes: bundle_upload.bytes,
            chain_sha256,
            captured_unix_ms: now,
        };
        let mut next = archive.index.as_ref().map_or_else(
            || Index {
                schema: ARCHIVE_SCHEMA.into(),
                set_id: id.clone(),
                installation_id: manifest.installation_id.clone(),
                source_lineage: lineage_hex(segment.lineage),
                header_sha256,
                baseline_sequence: manifest.database.commits,
                baseline_sha256: archive.database_sha256.clone(),
                checkpoints: Vec::new(),
            },
            |(index, _)| index.clone(),
        );
        next.checkpoints.push(checkpoint.clone());

        authorize()?;
        self.upload(id, &segment_upload)?;
        self.upload(id, &bundle_upload)?;
        // Objects first; the index names them only while the baseline is
        // still published (a collected set never gains an archive).
        let current = self.open_archive(id)?;
        if current.index.as_ref().map(|(i, _)| i) != archive.index.as_ref().map(|(i, _)| i) {
            return Err(pitr(
                "pitr_archive_conflict",
                "the archive changed while this checkpoint was prepared; the next run retries",
            ));
        }
        authorize()?;
        let bytes = encode(&next)?;
        let cond = match &archive.index {
            Some((_, etag)) => Cond::Match(etag),
            None => Cond::Create,
        };
        match self.data.put(&self.archive_key(id), &bytes, cond) {
            Ok(_) => Ok(checkpoint),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                match self.open_archive(id)?.index {
                    Some((index, _)) if index == next => Ok(checkpoint),
                    _ => Err(pitr(
                        "pitr_archive_conflict",
                        "the archive index commit was not confirmed; the next run retries from the committed index",
                    )),
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Replays the verified archive of `fetched`'s set onto its downloaded
    /// baseline (in place) up to exactly `target`, verifying every segment
    /// hash, the chain, contiguity, lineage and header, then the result and
    /// the checkpoint's recovery bundle.
    pub(in crate::server) fn replay_archive(
        &self,
        fetched: &Fetched,
        target: ArchiveTarget,
        dir: &FilePath,
    ) -> Result<Replayed, ApiError> {
        let id = &fetched.record.set_id;
        let manifest = &fetched.manifest;
        let Some(index) = self.read_index(id, &fetched.record.installation_id, manifest)? else {
            return Err(not_found(
                "pitr_archive_missing",
                "the set has no archived checkpoints; restore the snapshot without --archive-checkpoint",
            ));
        };
        self.replay_checkpoints(
            fetched,
            target,
            dir,
            &index.header_sha256,
            index.baseline_sequence,
            &index.checkpoints,
            work::Space::Legacy,
            None,
        )
    }

    /// Replays only checkpoints committed by this exact immutable HA head.
    pub(in crate::server) fn replay_archive_ha(
        &self,
        fetched: &Fetched,
        target: ArchiveTarget,
        dir: &FilePath,
        head: &HeadRef,
    ) -> Result<Replayed, ApiError> {
        self.replay_archive_ha_with_key(fetched, target, dir, head, None)
    }

    pub(in crate::server) fn replay_archive_ha_with_key(
        &self,
        fetched: &Fetched,
        target: ArchiveTarget,
        dir: &FilePath,
        head: &HeadRef,
        key: Option<&EncryptionKey>,
    ) -> Result<Replayed, ApiError> {
        self.replay_archive_ha_in(fetched, target, dir, head, work::Space::Legacy, key)
    }

    fn replay_archive_ha_in(
        &self,
        fetched: &Fetched,
        target: ArchiveTarget,
        dir: &FilePath,
        head: &HeadRef,
        space: work::Space<'_>,
        key: Option<&EncryptionKey>,
    ) -> Result<Replayed, ApiError> {
        let archive = self.open_archive_ha_at(head)?;
        archive.check_fetched(fetched)?;
        fetched.manifest.require_key(key)?;
        let Some(index) = &archive.index else {
            return Err(not_found(
                "pitr_archive_missing",
                "the set has no archived checkpoints; restore the snapshot without --archive-checkpoint",
            ));
        };
        let checkpoints: Vec<_> = index
            .checkpoints
            .iter()
            .map(|c| c.checkpoint.clone())
            .collect();
        self.replay_checkpoints(
            fetched,
            target,
            dir,
            &index.header_sha256,
            index.baseline_sequence,
            &checkpoints,
            space,
            key,
        )
    }

    /// Restores an exact HA head, including a head at its unchanged baseline.
    /// `None` means the verified downloaded baseline already is the head.
    pub(in crate::server) fn restore_ha_head(
        &self,
        fetched: &Fetched,
        dir: &FilePath,
        head: &HeadRef,
    ) -> Result<Option<Replayed>, ApiError> {
        self.restore_ha_head_with_key(fetched, dir, head, None)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn restore_ha_head_with_key(
        &self,
        fetched: &Fetched,
        dir: &FilePath,
        head: &HeadRef,
        key: Option<&EncryptionKey>,
    ) -> Result<Option<Replayed>, ApiError> {
        self.restore_ha_head_in_with_key(fetched, dir, head, work::Space::Legacy, key)
    }

    pub(super) fn restore_ha_head_in_with_key(
        &self,
        fetched: &Fetched,
        dir: &FilePath,
        head: &HeadRef,
        space: work::Space<'_>,
        key: Option<&EncryptionKey>,
    ) -> Result<Option<Replayed>, ApiError> {
        if head.index_sha256.is_some() {
            self.replay_archive_ha_in(fetched, ArchiveTarget::Latest, dir, head, space, key)
                .map(Some)
        } else {
            self.open_archive_ha_at(head)?.check_fetched(fetched)?;
            fetched.manifest.require_key(key)?;
            if let Some(key) = key {
                fetched
                    .manifest
                    .check_encrypted_header(&fetched.database, key)?;
            }
            Ok(None)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn replay_checkpoints(
        &self,
        fetched: &Fetched,
        target: ArchiveTarget,
        dir: &FilePath,
        header_sha256: &str,
        baseline_sequence: u64,
        checkpoints: &[Checkpoint],
        space: work::Space<'_>,
        key: Option<&EncryptionKey>,
    ) -> Result<Replayed, ApiError> {
        let id = &fetched.record.set_id;
        let manifest = &fetched.manifest;
        let position = match target {
            ArchiveTarget::Latest => checkpoints.len() - 1,
            ArchiveTarget::Sequence(sequence) => checkpoints
                .iter()
                .position(|c| c.sequence == sequence)
                .ok_or_else(|| {
                    let list: Vec<String> =
                        checkpoints.iter().map(|c| c.sequence.to_string()).collect();
                    pitr(
                        "pitr_target_unsupported",
                        format!(
                            "sequence {sequence} is not an archived checkpoint of this set; supported targets are exactly: {}",
                            list.join(", ")
                        ),
                    )
                })?,
        };
        let path = &checkpoints[..=position];
        let needed: u64 = path.iter().map(|c| c.segment_bytes).sum();
        space.before_replay(fetched.verification.bytes, needed, dir)?;
        let follower = ReplicaFollower::open(&fetched.database, key).map_err(|e| {
            note_engine_write(&e);
            corrupt(format!("the baseline cannot be replayed: {e}"))
        })?;
        if follower.applied_sequence() != baseline_sequence
            || follower.db().lineage().map(lineage_hex) != manifest.source_lineage
        {
            return Err(corrupt("the baseline does not match the archive"));
        }
        let follower = self.apply_segments(id, manifest, header_sha256, path, follower)?;
        let checkpoint = path[position].clone();
        let verification = seal_with_key(
            follower,
            &fetched.database,
            checkpoint.sequence,
            manifest,
            key,
        )?;
        let bundle = self.checkpoint_bundle(id, manifest, &checkpoint)?;
        Ok(Replayed {
            checkpoint,
            bundle,
            segments: path.len(),
            verification,
        })
    }

    #[cfg(test)]
    pub(in crate::server) fn follow_archive_ha(
        &self,
        record: &Record,
        manifest: &Manifest,
        database: &FilePath,
        head: &HeadRef,
    ) -> Result<Follow, ApiError> {
        self.follow_archive_ha_with_key(record, manifest, database, head, None, MAX_DATABASE_BYTES)
    }

    pub(in crate::server) fn follow_archive_ha_with_key(
        &self,
        record: &Record,
        manifest: &Manifest,
        database: &FilePath,
        head: &HeadRef,
        key: Option<&EncryptionKey>,
        capacity_bytes: u64,
    ) -> Result<Follow, ApiError> {
        let archive = self.open_archive_ha_at(head)?;
        if record.set_id != head.set_id
            || record.manifest_sha256 != head.manifest_sha256
            || manifest != &archive.manifest.manifest
        {
            return Err(corrupt("the followed baseline differs from the HA head"));
        }
        manifest.require_key(key)?;
        if let Some(key) = key {
            manifest.check_encrypted_header(database, key)?;
        }
        let follower = match ReplicaFollower::open(database, key) {
            Ok(follower) => follower,
            Err(
                crate::Error::EncryptionKeyRequired
                | crate::Error::EncryptionKeyMismatch { .. }
                | crate::Error::NotEncrypted,
            ) => {
                return Err(corrupt(
                    "the followed copy does not match the HA key/profile",
                ));
            }
            Err(error) => {
                return Ok(Follow::Reseed(format!(
                    "the copy cannot be followed: {error}"
                )));
            }
        };
        if follower.db().lineage().map(lineage_hex) != manifest.source_lineage {
            return Ok(Follow::Reseed("the copy has another lineage".into()));
        }
        let applied = follower.applied_sequence();
        if applied > head.sequence {
            return Ok(Follow::Reseed("the archive head moved backwards".into()));
        }
        let checkpoints: Vec<_> = archive
            .checkpoints()
            .iter()
            .map(|c| c.checkpoint.clone())
            .collect();
        let start = if applied == manifest.database.commits {
            0
        } else {
            match checkpoints.iter().position(|c| c.sequence == applied) {
                Some(position) => position + 1,
                None => {
                    return Ok(Follow::Reseed(format!(
                        "the copy at sequence {applied} is not an archived checkpoint of this set"
                    )));
                }
            }
        };
        let path = &checkpoints[start..];
        let Some(checkpoint) = path.last() else {
            return Ok(Follow::Current { sequence: applied });
        };
        let header = &archive
            .index
            .as_ref()
            .expect("checkpoints have an index")
            .header_sha256;
        check_follow_space(&follower, path, header, capacity_bytes)?;
        self.checkpoint_bundle(&record.set_id, manifest, checkpoint)?;
        let follower = self.apply_segments(&record.set_id, manifest, header, path, follower)?;
        seal_with_key(follower, database, head.sequence, manifest, key)?;
        Ok(Follow::Applied {
            sequence: head.sequence,
            segments: path.len(),
        })
    }

    /// Advances `database`, a verified copy of `record`'s baseline that
    /// earlier follows may already have advanced, to the newest archived
    /// checkpoint. Only the verified checkpoints after the copy's own
    /// position are applied, with the same checks as a replay, and the head
    /// checkpoint's recovery bundle is verified before any of them is; the
    /// copy is never moved past the verified head. A copy that is not at the
    /// baseline or an archived checkpoint of this chain cannot continue it
    /// and is reported for a re-seed. Store and verification failures are
    /// errors and leave the copy at a whole checkpoint.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn follow_archive(
        &self,
        record: &Record,
        manifest: &Manifest,
        database: &FilePath,
        capacity_bytes: u64,
    ) -> Result<Follow, ApiError> {
        let id = &record.set_id;
        let follower = match ReplicaFollower::open(database, None) {
            Ok(follower) => follower,
            Err(e) => return Ok(Follow::Reseed(format!("the copy cannot be followed: {e}"))),
        };
        if follower.db().lineage().map(lineage_hex) != manifest.source_lineage {
            return Ok(Follow::Reseed("the copy has another lineage".into()));
        }
        let applied = follower.applied_sequence();
        let Some(index) = self.read_index(id, &record.installation_id, manifest)? else {
            return Ok(if applied == manifest.database.commits {
                Follow::Current { sequence: applied }
            } else {
                Follow::Reseed("the copy is not at the baseline and the set has no archive".into())
            });
        };
        let start = if applied == index.baseline_sequence {
            0
        } else {
            match index.checkpoints.iter().position(|c| c.sequence == applied) {
                Some(position) => position + 1,
                None => {
                    return Ok(Follow::Reseed(format!(
                        "the copy at sequence {applied} is not an archived checkpoint of this set"
                    )));
                }
            }
        };
        let path = &index.checkpoints[start..];
        let Some(checkpoint) = path.last() else {
            return Ok(Follow::Current { sequence: applied });
        };
        check_follow_space(&follower, path, &index.header_sha256, capacity_bytes)?;
        self.checkpoint_bundle(id, manifest, checkpoint)?;
        let follower = self.apply_segments(id, manifest, &index.header_sha256, path, follower)?;
        seal(follower, database, checkpoint.sequence, manifest)?;
        Ok(Follow::Applied {
            sequence: checkpoint.sequence,
            segments: path.len(),
        })
    }

    /// The recovery bundle `checkpoint` names, checked against its hash
    /// and against `manifest` and the checkpoint's chain hash.
    fn checkpoint_bundle(
        &self,
        id: &str,
        manifest: &Manifest,
        checkpoint: &Checkpoint,
    ) -> Result<recovery_bundle::Bundle, ApiError> {
        let blob = self
            .data
            .get(
                &self.object_key(id, &checkpoint.bundle_sha256),
                checkpoint.bundle_bytes,
            )
            .map_err(missing_object)?;
        if blob.bytes.len() as u64 != checkpoint.bundle_bytes
            || sha_hex(&blob.bytes) != checkpoint.bundle_sha256
        {
            return Err(corrupt(
                "the checkpoint recovery bundle does not match its hash",
            ));
        }
        let bundle = recovery_bundle::parse(&blob.bytes).map_err(corrupt)?;
        check_bundle(&bundle, manifest, &checkpoint.chain_sha256)?;
        Ok(bundle)
    }

    /// The set's archive index checked against its baseline; `None` when
    /// the set has no archive.
    fn read_index(
        &self,
        id: &str,
        installation_id: &str,
        manifest: &Manifest,
    ) -> Result<Option<Index>, ApiError> {
        let database_sha256 = &manifest.check(id, installation_id)?.0.sha256;
        let key = self.archive_key(id);
        let index: Index = match self.data.get(&key, META_MAX) {
            Ok(blob) => decode(&key, &blob.bytes)?,
            Err(StoreError::NotFound) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        index.check(id, manifest, database_sha256)?;
        Ok(Some(index))
    }

    /// Downloads, verifies and applies `path`, contiguous checkpoints of
    /// `index` that continue `follower`, in batches that end on a
    /// checkpoint. The follower is consumed: each batch drops its old state
    /// before replaying (`ReplicaFollower::apply_owned`), and on any failure
    /// it is dropped with the error, its file truncated back to the last
    /// whole applied batch.
    fn apply_segments(
        &self,
        id: &str,
        manifest: &Manifest,
        header_sha256: &str,
        path: &[Checkpoint],
        follower: ReplicaFollower,
    ) -> Result<ReplicaFollower, ApiError> {
        self.apply_segments_in(id, manifest, header_sha256, path, follower, REPLAY_BATCH)
    }

    /// `apply_segments` closing a batch once it holds `batch_frames` frame
    /// bytes (`REPLAY_BATCH` outside tests).
    fn apply_segments_in(
        &self,
        id: &str,
        manifest: &Manifest,
        header_sha256: &str,
        path: &[Checkpoint],
        mut follower: ReplicaFollower,
        batch_frames: usize,
    ) -> Result<ReplicaFollower, ApiError> {
        let mut batch: Option<LogSegment> = None;
        for (n, c) in path.iter().enumerate() {
            let blob = self
                .data
                .get(&self.object_key(id, &c.segment_sha256), c.segment_bytes)
                .map_err(missing_object)?;
            if blob.bytes.len() as u64 != c.segment_bytes
                || sha_hex(&blob.bytes) != c.segment_sha256
            {
                return Err(corrupt("an archived segment does not match its hash"));
            }
            let segment = LogSegment::from_bytes(&blob.bytes)
                .map_err(|_| corrupt("an archived segment is invalid"))?;
            if segment.base_sequence != c.base_sequence
                || segment.last_sequence != c.sequence
                || Some(lineage_hex(segment.lineage)) != manifest.source_lineage
                || sha_hex(&segment.header) != header_sha256
            {
                return Err(corrupt("an archived segment does not match its checkpoint"));
            }
            // DD-009 decision 22(d), S2d ruling: one replay frame is one
            // archived checkpoint, downloaded and verified but not yet
            // applied. Only a disposable writer's restore enters a site.
            #[cfg(any(test, feature = "ha-fault-barriers"))]
            super::super::writer_fence::barrier_site::reach(
                super::super::writer_authority::barrier::Barrier::DuringRestoreReplay,
            );
            match &mut batch {
                Some(open) => {
                    open.frames.extend_from_slice(&segment.frames);
                    open.last_sequence = segment.last_sequence;
                    open.head_sequence = segment.last_sequence;
                }
                None => batch = Some(segment),
            }
            let last = n + 1 == path.len();
            if last
                || batch
                    .as_ref()
                    .is_some_and(|b| b.frames.len() >= batch_frames)
            {
                let ready = batch.take().expect("a batch is open");
                // Review F5: a replay write's failure is reported, still
                // typed, to a watching restore.
                let extend = |e: crate::Error| {
                    note_engine_write(&e);
                    corrupt(format!(
                        "the archived segments do not extend the baseline: {e}"
                    ))
                };
                #[cfg(any(test, feature = "ha-fault-barriers"))]
                super::inject::write(follower.path(), super::inject::Phase::ReplayWrite)
                    .map_err(|e| extend(e.into()))?;
                follower = follower.apply_owned(&ready).map_err(extend)?;
            }
        }
        Ok(follower)
    }
}

/// What one [`Sets::follow_archive`] step did to a copy.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) enum Follow {
    /// `segments` verified checkpoints were applied, up to `sequence`.
    Applied { sequence: u64, segments: usize },
    /// The copy is at the newest archived checkpoint (or the baseline).
    Current { sequence: u64 },
    /// The copy cannot continue this archive; seed a fresh copy.
    Reseed(String),
}

fn missing_object(e: StoreError) -> ApiError {
    match e {
        StoreError::NotFound => corrupt("an archived checkpoint object is missing"),
        StoreError::TooLarge => corrupt("an archived object is larger than its index entry"),
        e => e.into(),
    }
}

/// Closes `follower` at exactly `sequence` and verifies the file it wrote.
fn seal(
    follower: ReplicaFollower,
    database: &FilePath,
    sequence: u64,
    manifest: &Manifest,
) -> Result<maintenance::Verification, ApiError> {
    seal_with_key(follower, database, sequence, manifest, None)
}

fn seal_with_key(
    follower: ReplicaFollower,
    database: &FilePath,
    sequence: u64,
    manifest: &Manifest,
    key: Option<&EncryptionKey>,
) -> Result<maintenance::Verification, ApiError> {
    manifest.require_key(key)?;
    if follower.applied_sequence() != sequence {
        return Err(corrupt("the replay did not reach the checkpoint"));
    }
    follower.promote().close().map_err(|e| {
        note_engine_write(&e);
        corrupt(format!("the replayed database cannot be closed: {e}"))
    })?;
    if let Some(key) = key {
        manifest.check_encrypted_header(database, key)?;
    }
    let (verification, detail) = verify_snapshot(database, key)?;
    if verification.inspection.commits != sequence
        || verification.inspection.incomplete_tail_bytes != 0
        || detail.lineage.map(lineage_hex) != manifest.source_lineage
    {
        return Err(corrupt("the replayed database differs from its checkpoint"));
    }
    Ok(verification)
}

pub(in crate::server) struct HaObject {
    pub name: String,
    pub sha256: String,
    pub etag: String,
}

impl Sets {
    /// Amendment 3 AB4's completeness statement (`dd009-e7-scope.md`):
    /// H reads manifest.json, every manifest object, every checkpoint's
    /// segment and bundle, and the index. Return that exact set, ordered
    /// by name, after reading and hashing each data-store object.
    ///
    /// Whole-object ETag reads are limited to 64 MiB per object and 256 MiB
    /// total per closure to bound memory/I/O until RK1 is resolved: add an
    /// ObjectStore properties method with an Azure HEAD override before
    /// production-sized baselines. Opening also reads bounded metadata.
    pub(in crate::server) fn ha_head_objects(
        &self,
        head: &HeadRef,
    ) -> Result<Vec<HaObject>, ApiError> {
        const MAX_HA_OBJECT_BYTES: u64 = 64 << 20;
        const MAX_HA_CLOSURE_BYTES: u64 = 256 << 20;
        let archive = self.open_archive_ha_at(head)?;
        let mut objects = std::collections::BTreeMap::new();
        objects.insert(
            self.manifest_key(&head.set_id),
            head.manifest_sha256.clone(),
        );
        for object in &archive.manifest.manifest.objects {
            objects.insert(
                self.object_key(&head.set_id, &object.sha256),
                object.sha256.clone(),
            );
        }
        for checkpoint in archive.checkpoints() {
            for digest in [
                &checkpoint.checkpoint.segment_sha256,
                &checkpoint.checkpoint.bundle_sha256,
            ] {
                objects.insert(self.object_key(&head.set_id, digest), digest.clone());
            }
        }
        if let Some(digest) = &head.index_sha256 {
            objects.insert(self.object_key(&head.set_id, digest), digest.clone());
        }
        let mut total = 0u64;
        let mut references = Vec::with_capacity(objects.len());
        for (name, sha256) in objects {
            let unavailable = || {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "ha_head_objects_unavailable",
                    "HA closure object is unreadable or exceeds the bounded ETag read budget",
                )
            };
            let remaining = MAX_HA_CLOSURE_BYTES
                .saturating_sub(total)
                .min(MAX_HA_OBJECT_BYTES);
            let blob = self.data.get(&name, remaining).map_err(|_| unavailable())?;
            if blob.bytes.len() as u64 > remaining {
                return Err(unavailable());
            }
            total += blob.bytes.len() as u64;
            if sha_hex(&blob.bytes) != sha256 || blob.etag.is_empty() {
                return Err(corrupt("the HA closure object digest or ETag is invalid"));
            }
            references.push(HaObject {
                name,
                sha256,
                etag: blob.etag,
            });
        }
        Ok(references)
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::{self, Fault, Memory, Op};
    use super::*;
    use crate::Database;

    const PREFIX: &str = "ha/";
    const AUTHORITY_KEY: &str = "ha/authority.json";
    const INSTALL: &str = "installation";

    struct Env {
        meta: Arc<Memory>,
        data: Arc<Memory>,
        sets: Sets,
        authority: Arc<AuthorityStore>,
        claim: Claim,
        observed: Observed,
        archive: HaArchive,
        segment: LogSegment,
        uploads: [Upload; 2],
        dir: tempfile::TempDir,
    }

    fn bundle_bytes(manifest: &Manifest, chain: &str) -> Vec<u8> {
        let config = serde_json::from_value(serde_json::json!({
            "tenants": [], "accounts": [], "credentials": [],
            "webhook_subscriptions": 0, "secret_references": [],
            "excluded": recovery_bundle::EXCLUDED,
        }))
        .unwrap();
        let bundle = recovery_bundle::bundle(
            config,
            &manifest.installation_id,
            manifest
                .source_lineage
                .as_ref()
                .map(|s| u64::from_str_radix(s, 16).unwrap()),
            chain,
            manifest.policy.clone(),
            None,
            2,
        );
        serde_json::to_vec(&bundle).unwrap()
    }

    fn setup() -> Env {
        setup_profile(None)
    }

    fn setup_profile(key: Option<&EncryptionKey>) -> Env {
        setup_sized(key, 0)
    }

    /// Bytes of each of `setup_sized`'s extra baseline payloads.
    const EXTRA_PAYLOAD: usize = 16 << 10;

    /// `setup_profile` whose baseline also holds `extra` records (IDs from
    /// 100) of `EXTRA_PAYLOAD` bytes each, one commit apiece.
    fn setup_sized(key: Option<&EncryptionKey>, extra: u64) -> Env {
        let meta = Arc::new(Memory::default());
        let data = Arc::new(Memory::default());
        let sets = Sets::new(meta.clone(), data.clone(), false, PREFIX.into());
        let authority = Arc::new(AuthorityStore::new(meta.clone(), PREFIX.into()));
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.vlite");
        let mut database = Database::create_with_options(
            &source,
            3,
            crate::CreateOptions {
                encryption: key.cloned(),
                commit_timestamps: key.is_some(),
                ..Default::default()
            },
        )
        .unwrap();
        database.put(1, &[1.0, 0.0, 0.0], b"one").unwrap();
        for i in 0..extra {
            let payload = vec![i as u8; EXTRA_PAYLOAD];
            database.put(100 + i, &[0.0, 0.0, 1.0], &payload).unwrap();
        }
        database.close().unwrap();
        let snapshot = dir.path().join("snapshot.vlite");
        match key {
            Some(key) => maintenance::backup_with_key(&source, &snapshot, key),
            None => maintenance::backup(&source, &snapshot),
        }
        .unwrap();
        let (verification, detail) = verify_snapshot(&snapshot, key).unwrap();
        let database_upload = Upload::file(ROLE_DATABASE, snapshot.clone()).unwrap();
        let id = new_set_id(1_700_000_000_000).unwrap();
        let mut manifest = Manifest::new(
            &id,
            INSTALL,
            1,
            &verification,
            &detail,
            &[],
            fake::policy_capture(),
        );
        let baseline_bundle = bundle_bytes(&manifest, &database_upload.sha256);
        let uploads = [database_upload, Upload::bytes(ROLE_BUNDLE, baseline_bundle)];
        manifest.objects = uploads
            .iter()
            .map(|u| ObjectEntry {
                role: u.role.into(),
                sha256: u.sha256.clone(),
                bytes: u.bytes,
            })
            .collect();
        let created = authority
            .create(INSTALL, "scope", manifest.source_lineage.as_ref().unwrap())
            .unwrap();
        let (claim, _) = authority.claim(&created, 1).unwrap();
        let schema = if let Some(key) = key {
            manifest.encrypted = true;
            manifest.database.header_sha256 =
                Some(encrypted_header_sha256(&snapshot, key).unwrap());
            HA_ENCRYPTED_MANIFEST_SCHEMA
        } else {
            HA_MANIFEST_SCHEMA
        };
        let manifest = HaManifest {
            schema: schema.into(),
            authority: HaIdentity {
                writer_id: claim.writer_id.clone(),
                epoch: claim.epoch,
                scope_id: created.record.scope_id,
                lineage: manifest.source_lineage.clone().unwrap(),
            },
            manifest,
        };
        let observed = sets
            .publish_ha_with_key(&authority, &claim, &manifest, &uploads, 1, &fake::open, key)
            .unwrap();
        let archive = sets.open_archive_ha(&authority, &claim).unwrap();
        let mut database = Database::open_inner(&source, key).unwrap();
        database.put(2, &[0.0, 1.0, 0.0], b"two").unwrap();
        let segment = database
            .export_log(archive.next_base(), MAX_SEGMENT_BYTES)
            .unwrap();
        database.close().unwrap();
        Env {
            meta,
            data,
            sets,
            authority,
            claim,
            observed,
            archive,
            segment,
            uploads,
            dir,
        }
    }

    #[allow(clippy::result_large_err)]
    fn append(env: &Env) -> Result<HaCheckpoint, HaArchiveError> {
        env.sets.append_checkpoint_ha(
            &env.archive,
            &env.segment,
            &|chain| Ok(bundle_bytes(&env.archive.manifest.manifest, chain)),
            2,
            &fake::open,
            &env.authority,
            &env.claim,
        )
    }

    #[test]
    fn maintenance_baseline_rejects_non_current_or_indexed_heads() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_profile(Some(&key));
        let scratch = tempfile::tempdir().unwrap();
        let head = &env.archive.head;
        let record = &env.observed.record;
        let verify = |record: &AuthorityRecord, head: &HeadRef| {
            env.sets.verify_maintenance_baseline(
                record,
                head,
                &key,
                scratch.path(),
                MAX_DATABASE_BYTES,
                2,
            )
        };
        let mut different = head.clone();
        different.sequence += 1;
        assert!(verify(record, &different).is_err());
        let mut wrong_sequence = record.clone();
        wrong_sequence.head = Some(different.clone());
        assert!(verify(&wrong_sequence, &different).is_err());
        different.index_sha256 = Some("a".repeat(64));
        let mut indexed = record.clone();
        indexed.head = Some(different.clone());
        assert_eq!(
            verify(&indexed, &different).unwrap_err().code,
            "maintenance_full_baseline_required"
        );
        let mut recovering = record.clone();
        recovering.phase = Phase::Recovering;
        assert!(verify(&recovering, head).is_err());
        let mut stale = record.clone();
        stale.epoch += 1;
        assert!(verify(&stale, head).is_err());
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(scratch.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn serving_manifest_requires_the_observed_writer_and_encrypted_profile() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_profile(Some(&key));
        let record = &env.observed.record;
        let check = |record: &AuthorityRecord| env.sets.installed_manifest(record);
        assert_eq!(check(record).unwrap(), env.archive.head.manifest_sha256);
        let installed = env.sets.installed_archive(record).unwrap();
        let bytes = std::fs::metadata(env.dir.path().join("snapshot.vlite"))
            .unwrap()
            .len();
        let download = 2 * bytes + env.uploads[1].bytes + RESTORE_SPACE_MARGIN;
        installed
            .check_initial_follower(&env.segment.header, bytes, download)
            .unwrap();
        assert_eq!(
            installed
                .check_initial_follower(&env.segment.header, bytes, download - 1)
                .unwrap_err()
                .code,
            "reader_storage_insufficient"
        );
        assert_eq!(
            installed
                .check_initial_follower(&env.segment.header, bytes - 1, download)
                .unwrap_err()
                .code,
            "reader_capacity_exceeded"
        );
        assert!(
            installed
                .check_initial_follower(b"another log", bytes, download)
                .is_err()
        );
        let mut foreign = record.clone();
        let writer = foreign.writer_id.as_mut().unwrap();
        writer.replace_range(..1, if writer.starts_with('0') { "1" } else { "0" });
        assert!(check(&foreign).is_err());
        let mut other = record.clone();
        other.scope_id = "other".into();
        assert!(check(&other).is_err());
        let plain = setup();
        assert!(
            plain
                .sets
                .installed_manifest(&plain.observed.record)
                .is_err()
        );
    }

    #[test]
    fn encrypted_reader_replica_must_fit_replay_and_both_slots() {
        let key = EncryptionKey::from_bytes([7; 32]);
        for extra in [0, 1] {
            let env = setup_sized(Some(&key), extra);
            let source = env.dir.path().join("source.vlite");
            let mut db = Database::open_encrypted(&source, &key).unwrap();
            db.put(3, &[0.0, 0.0, 1.0], &[3; 8192]).unwrap();
            let segment = db
                .export_log(env.archive.next_base(), MAX_SEGMENT_BYTES)
                .unwrap();
            db.close().unwrap();
            env.sets
                .append_checkpoint_ha_with_key(
                    &env.archive,
                    &segment,
                    &|chain| Ok(bundle_bytes(&env.archive.manifest.manifest, chain)),
                    3,
                    &fake::open,
                    &env.authority,
                    &env.claim,
                    Some(&key),
                )
                .unwrap();
            let mut installed = env
                .sets
                .installed_archive(&env.authority.read().unwrap().record)
                .unwrap();
            let copy = std::fs::metadata(source).unwrap().len();
            let baseline = env.uploads[0].bytes;
            let replay = baseline + 2 * segment.to_bytes().len() as u64;
            let duplicate = 2 * copy;
            assert_eq!(replay > duplicate, extra == 0);
            let peak = replay.max(duplicate);
            assert!(peak > 2 * baseline + env.uploads[1].bytes);
            let check = |space| installed.check_initial_follower(&segment.header, copy, space);
            check(peak + RESTORE_SPACE_MARGIN).unwrap();
            assert_eq!(
                check(peak + RESTORE_SPACE_MARGIN - 1).unwrap_err().code,
                "reader_storage_insufficient"
            );
            installed.index.as_mut().unwrap().checkpoints[0]
                .checkpoint
                .segment_bytes = 1 << 63;
            assert_eq!(
                installed
                    .check_initial_follower(&segment.header, u64::MAX, 8 << 30)
                    .unwrap_err()
                    .code,
                "reader_storage_insufficient"
            );
        }
    }

    #[test]
    fn maintenance_baseline_checks_published_identity_and_manifest_digest() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_profile(Some(&key));
        let head = &env.archive.head;
        let scratch = tempfile::tempdir().unwrap();
        let verify = |record: &AuthorityRecord| {
            env.sets.verify_maintenance_baseline(
                record,
                head,
                &key,
                scratch.path(),
                MAX_DATABASE_BYTES,
                2,
            )
        };
        let record = &env.observed.record;
        for field in 0..4 {
            let mut foreign = record.clone();
            match field {
                0 => foreign.scope_id = "another-scope".into(),
                1 => foreign.installation_id = "another-installation".into(),
                2 => {
                    foreign.lineage = format!(
                        "{:016x}",
                        1 ^ u64::from_str_radix(&record.lineage, 16).unwrap()
                    )
                }
                _ => foreign.writer_id = Some("f".repeat(32)),
            }
            assert!(verify(&foreign).is_err(), "identity field {field}");
        }
        let name = env.sets.manifest_key(&head.set_id);
        let mut bytes = env.data.raw(&name).unwrap();
        bytes.push(b' ');
        env.data.set_raw(&name, &bytes);
        assert!(verify(record).is_err());
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(scratch.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn maintenance_baseline_restores_with_key_and_cleans_only_its_pin() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_profile(Some(&key));
        let scratch = tempfile::tempdir().unwrap();
        let head = &env.archive.head;
        let existing = env
            .sets
            .pin_reader(&head.set_id, "another restore", 2)
            .unwrap();
        let metadata = env.meta.names();
        let verify = |key: &EncryptionKey, capacity| {
            env.sets.verify_maintenance_baseline(
                &env.observed.record,
                head,
                key,
                scratch.path(),
                capacity,
                3,
            )
        };
        let size = env.uploads[0].bytes;
        assert_eq!(
            verify(&key, size - 1).unwrap_err().code,
            "reader_capacity_exceeded"
        );
        FREE_BYTES.with(|free| free.set(Some(Some(0))));
        let no_space = verify(&key, size);
        FREE_BYTES.with(|free| free.set(None));
        assert_eq!(no_space.unwrap_err().code, "restore_insufficient_space");
        assert!(verify(&EncryptionKey::from_bytes([8; 32]), size).is_err());
        assert_eq!(
            verify(&key, size).unwrap(),
            (head.chain_sha256.clone(), size)
        );
        let object = env.sets.object_key(&head.set_id, &head.chain_sha256);
        let mut bytes = env.data.raw(&object).unwrap();
        bytes[0] ^= 1;
        env.data.set_raw(&object, &bytes);
        assert!(verify(&key, size).is_err());
        assert_eq!(env.meta.names(), metadata);
        assert!(env.sets.reader_pinned(&head.set_id, &existing.id).unwrap());
        assert_eq!(env.authority.read().unwrap(), env.observed);
        assert!(scratch.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn maintenance_baseline_rejects_plaintext_and_authenticated_metadata_with_tail() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let scratch = tempfile::tempdir().unwrap();
        let plain = setup();
        assert!(
            plain
                .sets
                .verify_maintenance_baseline(
                    &plain.observed.record,
                    &plain.archive.head,
                    &key,
                    scratch.path(),
                    MAX_DATABASE_BYTES,
                    2,
                )
                .is_err()
        );

        let env = setup_profile(Some(&key));
        let mut head = env.archive.head.clone();
        let mut manifest = env.archive.manifest.clone();
        let name = env.sets.object_key(&head.set_id, &head.chain_sha256);
        let mut bytes = env.data.raw(&name).unwrap();
        bytes.extend_from_slice(&env.segment.frames[..1]);
        let database = &mut manifest.manifest.objects[0];
        database.sha256 = sha_hex(&bytes);
        database.bytes = bytes.len() as u64;
        manifest.manifest.database.bytes = database.bytes;
        manifest.manifest.database.crc32 = crate::format::crc32(&bytes);
        head.chain_sha256 = database.sha256.clone();
        env.data.set_raw(
            &env.sets.object_key(&head.set_id, &head.chain_sha256),
            &bytes,
        );
        let bundle_bytes = bundle_bytes(&manifest.manifest, &head.chain_sha256);
        let bundle = &mut manifest.manifest.objects[1];
        bundle.sha256 = sha_hex(&bundle_bytes);
        bundle.bytes = bundle_bytes.len() as u64;
        env.data.set_raw(
            &env.sets.object_key(&head.set_id, &bundle.sha256),
            &bundle_bytes,
        );
        let manifest_bytes = encode(&manifest).unwrap();
        head.manifest_sha256 = sha_hex(&manifest_bytes);
        env.data
            .set_raw(&env.sets.manifest_key(&head.set_id), &manifest_bytes);
        let record_key = env.sets.record_key(&head.set_id);
        let mut published = decode_record(
            &record_key,
            &env.meta.raw(&record_key).unwrap(),
            &head.set_id,
        )
        .unwrap();
        published.manifest_sha256 = head.manifest_sha256.clone();
        env.meta.set_raw(&record_key, &encode(&published).unwrap());
        let mut record = env.observed.record.clone();
        record.head = Some(head.clone());
        assert!(
            env.sets
                .verify_maintenance_baseline(
                    &record,
                    &head,
                    &key,
                    scratch.path(),
                    MAX_DATABASE_BYTES,
                    2
                )
                .unwrap_err()
                .message
                .contains("incomplete")
        );
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(scratch.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn encrypted_ha_exact_head_and_tail_preserve_ciphertext_and_revisions() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let wrong = EncryptionKey::from_bytes([8; 32]);
        let env = setup_profile(Some(&key));
        let baseline = &env.archive.head;
        let pin = env
            .sets
            .pin(&baseline.set_id, "restore", PinKind::Operation, 2)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let fetch = |dir: &FilePath, key| {
            env.sets
                .fetch_with_key(&baseline.set_id, &pin.id, dir, MAX_DATABASE_BYTES, key)
        };
        for key in [None, Some(&wrong)] {
            assert!(fetch(tempfile::tempdir().unwrap().path(), key).is_err());
        }
        assert!(
            env.sets
                .fetch_with_key(&baseline.set_id, &pin.id, dir.path(), 1, Some(&key))
                .is_err()
        );
        assert!(
            env.sets
                .fetch_with_key(
                    &baseline.set_id,
                    "no-pin",
                    dir.path(),
                    MAX_DATABASE_BYTES,
                    Some(&key)
                )
                .is_err()
        );
        assert!(!dir.path().join("database.vlite").exists());
        let fetched = fetch(dir.path(), Some(&key)).unwrap();
        assert!(Database::open(&fetched.database).is_err());
        for absent_or_wrong in [None, Some(&wrong)] {
            assert!(
                env.sets
                    .restore_ha_head_with_key(&fetched, dir.path(), baseline, absent_or_wrong)
                    .is_err()
            );
        }
        assert!(
            env.sets
                .restore_ha_head_with_key(&fetched, dir.path(), baseline, Some(&key))
                .unwrap()
                .is_none()
        );
        #[allow(clippy::result_large_err)]
        let append_suffix = |archive: &HaArchive, segment: &LogSegment, key| {
            env.sets.append_checkpoint_ha_with_key(
                archive,
                segment,
                &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                3,
                &fake::open,
                &env.authority,
                &env.claim,
                key,
            )
        };
        let names = env.data.names();
        let mut truncated = env.segment.clone();
        truncated.frames.pop();
        let plain = setup();
        let mut damaged = env.segment.clone();
        damaged.frames = plain.segment.frames.clone(); // valid plaintext frames, authentic encrypted header
        let foreign = setup_profile(Some(&key));
        let mut foreign_frames = env.segment.clone();
        foreign_frames.frames = foreign.segment.frames;
        for (segment, key) in [
            (&env.segment, None),
            (&env.segment, Some(&wrong)),
            (&truncated, Some(&key)),
            (&foreign_frames, Some(&key)),
            (&damaged, Some(&key)),
        ] {
            assert!(append_suffix(&env.archive, segment, key).is_err());
        }
        assert_eq!(env.data.names(), names);
        assert_eq!(env.authority.read().unwrap(), env.observed);
        append_suffix(&env.archive, &env.segment, Some(&key)).unwrap();
        let frozen = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();

        let source = env.dir.path().join("source.vlite");
        let mut db = Database::open_encrypted(&source, &key).unwrap();
        db.put(1, &[0.0, 0.0, 1.0], b"one updated").unwrap();
        let revision = db.revision(1).unwrap();
        let lineage = db.lineage();
        let segment = db
            .export_log(frozen.next_base(), MAX_SEGMENT_BYTES)
            .unwrap();
        db.close().unwrap();
        append_suffix(&frozen, &segment, Some(&key)).unwrap();
        let latest = env.authority.read().unwrap().record.head.unwrap();
        let plan = env.sets.restore_plan(&latest).unwrap();
        assert!(plan.segments > 0);
        let installed = env.sets.open_archive_ha_at(&latest).unwrap();
        let exact = std::fs::metadata(&source).unwrap().len();
        let segments = (env.segment.to_bytes().len() + segment.to_bytes().len()) as u64;
        let peak = (plan.database + 2 * segments)
            .max(2 * exact)
            .max(2 * plan.database + plan.bundle)
            + RESTORE_SPACE_MARGIN;
        installed
            .check_initial_follower(&segment.header, exact, peak)
            .unwrap();
        assert_eq!(
            installed
                .check_initial_follower(&segment.header, exact, peak - 1)
                .unwrap_err()
                .code,
            "reader_storage_insufficient"
        );
        assert_eq!(
            installed
                .check_initial_follower(&segment.header, exact - 1, 1 << 30)
                .unwrap_err()
                .code,
            "reader_capacity_exceeded"
        );
        // Decision 24(e): the key-aware plan agrees with the download's
        // profile check from the same metadata.
        assert_eq!(
            env.sets.restore_plan_with_key(&latest, Some(&key)).unwrap(),
            plan
        );
        let keyless = env.sets.restore_plan_with_key(&latest, None).unwrap_err();
        assert_eq!(keyless.code, "cloud_set_corrupt");
        assert_eq!(
            keyless.message,
            "the encrypted archive requires a database key"
        );

        let before = hash_file(&fetched.database).unwrap();
        for key in [None, Some(&wrong)] {
            assert!(
                env.sets
                    .restore_ha_head_with_key(&fetched, dir.path(), &frozen.head, key)
                    .is_err()
            );
        }
        assert_eq!(hash_file(&fetched.database).unwrap(), before);
        let replay = env
            .sets
            .restore_ha_head_with_key(&fetched, dir.path(), &frozen.head, Some(&key))
            .unwrap()
            .unwrap();
        assert_eq!(replay.verification.inspection.commits, frozen.head.sequence);
        let db = Database::open_encrypted(&fetched.database, &key).unwrap();
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"one");
        assert_eq!(db.revision(1).unwrap(), Some(baseline.sequence));
        assert_eq!(db.revision(2).unwrap(), Some(frozen.head.sequence));
        db.close().unwrap();
        let capacity = std::fs::metadata(&source).unwrap().len();
        let follow = |key, capacity| {
            env.sets.follow_archive_ha_with_key(
                &fetched.record,
                &fetched.manifest,
                &fetched.database,
                &latest,
                key,
                capacity,
            )
        };
        let before = hash_file(&fetched.database).unwrap();
        for key in [None, Some(&wrong)] {
            assert!(follow(key, capacity).is_err());
        }
        assert_eq!(
            follow(Some(&key), capacity - 1).unwrap_err().code,
            "reader_capacity_exceeded"
        );
        assert_eq!(hash_file(&fetched.database).unwrap(), before);
        assert_eq!(
            follow(Some(&key), capacity).unwrap(),
            Follow::Applied {
                sequence: latest.sequence,
                segments: 1
            }
        );
        assert_eq!(
            follow(Some(&key), capacity).unwrap(),
            Follow::Current {
                sequence: latest.sequence
            }
        );
        assert!(follow(Some(&wrong), capacity).is_err());
        assert_eq!(
            hash_file(&source).unwrap(),
            hash_file(&fetched.database).unwrap()
        );
        let db = Database::open_encrypted(&fetched.database, &key).unwrap();
        assert_eq!(db.lineage(), lineage);
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"one updated");
        assert_eq!(db.revision(1).unwrap(), revision);
        assert_eq!(db.revision(2).unwrap(), Some(frozen.head.sequence));
        db.close().unwrap();
        assert!(maintenance::verify(&fetched.database).is_err());
        env.sets.release(&baseline.set_id, &pin.id, 4).unwrap();
    }

    /// ITEM-010 (MEAS-003/007): an encrypted HA replay never holds the
    /// baseline's resident state beside the state its reload rebuilds, a
    /// failed replay leaves the download's exact bytes, which reopen at the
    /// baseline, and the replay then reaches the head's exact state.
    #[test]
    fn encrypted_ha_replay_drops_the_baseline_state_before_its_reload() {
        use crate::test_globals::{LIVE, PEAK, measuring};
        use std::sync::atomic::Ordering::Relaxed;
        const EXTRA: u64 = 256;
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_sized(Some(&key), EXTRA);
        env.sets
            .append_checkpoint_ha_with_key(
                &env.archive,
                &env.segment,
                &|chain| Ok(bundle_bytes(&env.archive.manifest.manifest, chain)),
                2,
                &fake::open,
                &env.authority,
                &env.claim,
                Some(&key),
            )
            .unwrap();
        let head = env.authority.read().unwrap().record.head.unwrap();
        let baseline = &env.archive.head;
        assert!(head.sequence > baseline.sequence);
        let pin = env
            .sets
            .pin(&baseline.set_id, "restore", PinKind::Operation, 2)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let fetched = env
            .sets
            .fetch_with_key(
                &baseline.set_id,
                &pin.id,
                dir.path(),
                MAX_DATABASE_BYTES,
                Some(&key),
            )
            .unwrap();
        let downloaded = hash_file(&fetched.database).unwrap();
        let restore = || {
            env.sets
                .restore_ha_head_with_key(&fetched, dir.path(), &head, Some(&key))
        };

        // A replay that fails at its archived write drops its follower and
        // leaves the downloaded bytes, which reopen at the baseline.
        super::super::inject::arm(dir.path(), super::super::inject::Phase::ReplayWrite, 1).unwrap();
        assert!(restore().is_err());
        assert_eq!(hash_file(&fetched.database).unwrap(), downloaded);
        let reopened = ReplicaFollower::open(&fetched.database, Some(&key)).unwrap();
        assert_eq!(reopened.applied_sequence(), baseline.sequence);
        drop(reopened);
        assert_eq!(hash_file(&fetched.database).unwrap(), downloaded);

        let scratch = tempfile::tempdir().unwrap();
        let copy = scratch.path().join("copy.vlite");
        std::fs::copy(&fetched.database, &copy).unwrap();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let open = measuring();
        let session = open.session();
        pool.broadcast(|_| session.enroll());
        let (held, load, peak, replayed) = pool.install(|| {
            let live = || LIVE.load(Relaxed);
            // The allocator counts this session's frees as well as its
            // allocations: a block it saw allocated and freed leaves nothing.
            let start = live();
            let block = std::hint::black_box(vec![1u8; 1 << 20]);
            assert_eq!(live() - start, 1 << 20);
            drop(block);
            assert_eq!(live(), start);
            // A lone full load of the baseline, and its resident state:
            // what dropping it frees.
            let start = live();
            PEAK.store(start, Relaxed);
            let follower = ReplicaFollower::open(&copy, Some(&key)).unwrap();
            let load = PEAK.load(Relaxed) - start;
            assert_eq!(follower.applied_sequence(), baseline.sequence);
            let before = live();
            drop(follower);
            let held = before - live();
            assert_eq!(live(), start);
            let start = live();
            PEAK.store(start, Relaxed);
            let replayed = restore().unwrap().unwrap();
            (held, load, PEAK.load(Relaxed) - start, replayed)
        });
        drop(open);
        eprintln!(
            "ITEM-010 encrypted replay: baseline state {held} bytes, lone baseline load peak \
             {load} bytes, replay peak {peak} bytes"
        );
        assert!(held >= (EXTRA as usize * EXTRA_PAYLOAD) as isize, "{held}");
        assert!(load >= held, "{load} {held}");
        // Each replay load holds what a lone load does, plus the appended
        // record and bounded bookkeeping; never the old state beside it.
        assert!(
            peak < load + held / 2,
            "the replay held the baseline beside its reload: peak {peak}, lone load {load}, \
             baseline {held}"
        );

        assert_eq!(replayed.verification.inspection.commits, head.sequence);
        assert_eq!(replayed.segments, 1);
        let source = env.dir.path().join("source.vlite");
        assert_eq!(
            hash_file(&fetched.database).unwrap(),
            hash_file(&source).unwrap()
        );
        let db = Database::open_encrypted(&fetched.database, &key).unwrap();
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"one");
        assert_eq!(db.get(2).unwrap().unwrap().payload, b"two");
        assert_eq!(db.revision(2).unwrap(), Some(head.sequence));
        for i in [0, EXTRA - 1] {
            assert_eq!(
                db.get(100 + i).unwrap().unwrap().payload,
                vec![i as u8; EXTRA_PAYLOAD]
            );
        }
        assert!(db.get(100 + EXTRA).unwrap().is_none());
        db.close().unwrap();
        env.sets.release(&baseline.set_id, &pin.id, 4).unwrap();
    }

    /// ITEM-010: a replay in several nonempty batches whose second batch
    /// fails after its append (an archived segment whose hash and checkpoint
    /// binding are valid, but whose frames or sequence its reload refuses)
    /// leaves exactly the first batch's bytes. They reopen at its checkpoint
    /// and then take the remaining checkpoints to the expected state.
    #[test]
    fn encrypted_multi_batch_replay_failing_after_an_append_keeps_the_first_batch() {
        let key = EncryptionKey::from_bytes([7; 32]);
        let env = setup_profile(Some(&key));
        let source = env.dir.path().join("source.vlite");
        let append_with = |segment: &LogSegment| {
            let archive = env
                .sets
                .open_archive_ha(&env.authority, &env.claim)
                .unwrap();
            env.sets
                .append_checkpoint_ha_with_key(
                    &archive,
                    segment,
                    &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                    2,
                    &fake::open,
                    &env.authority,
                    &env.claim,
                    Some(&key),
                )
                .unwrap();
        };
        // Checkpoints of record 2, then records 3 and 4, then record 5.
        append_with(&env.segment);
        for ids in [&[3u64, 4][..], &[5]] {
            let archive = env
                .sets
                .open_archive_ha(&env.authority, &env.claim)
                .unwrap();
            let mut database = Database::open_inner(&source, Some(&key)).unwrap();
            for &id in ids {
                database
                    .put(id, &[0.0, 1.0, 1.0], format!("record {id}").as_bytes())
                    .unwrap();
            }
            let segment = database
                .export_log(archive.next_base(), MAX_SEGMENT_BYTES)
                .unwrap();
            database.close().unwrap();
            append_with(&segment);
        }
        let archive = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        let path: Vec<Checkpoint> = archive
            .checkpoints()
            .iter()
            .map(|c| c.checkpoint.clone())
            .collect();
        assert_eq!(path.len(), 3);
        assert!(path.iter().all(|c| c.sequence > c.base_sequence));
        let id = &archive.head.set_id;
        let manifest = &archive.manifest.manifest;
        let header = &archive.index.as_ref().unwrap().header_sha256;
        let baseline = env.dir.path().join("snapshot.vlite");
        let scratch = tempfile::tempdir().unwrap();
        let copy = |name: &str| {
            let file = scratch.path().join(name);
            std::fs::copy(&baseline, &file).unwrap();
            file
        };
        // One batch per checkpoint: every frame count reaches a 1-byte bound.
        let apply = |path: &[Checkpoint], follower: ReplicaFollower, batch_frames| {
            env.sets
                .apply_segments_in(id, manifest, header, path, follower, batch_frames)
        };
        let open = |file: &FilePath| ReplicaFollower::open(file, Some(&key)).unwrap();

        let first = copy("first.vlite");
        let follower = apply(&path[..1], open(&first), 1).unwrap();
        assert_eq!(follower.applied_sequence(), path[0].sequence);
        drop(follower);
        let first = std::fs::read(&first).unwrap();
        assert!(first.len() as u64 > std::fs::metadata(&baseline).unwrap().len());
        // The expected state: every checkpoint in one deployed-size batch.
        let full = copy("full.vlite");
        drop(apply(&path, open(&full), REPLAY_BATCH).unwrap());
        let full = std::fs::read(&full).unwrap();
        assert_eq!(full, std::fs::read(&source).unwrap());

        let object = |sha: &str| env.sets.object_key(id, sha);
        let real = LogSegment::from_bytes(&env.data.raw(&object(&path[1].segment_sha256)).unwrap())
            .unwrap();
        assert!(!real.frames.is_empty());
        let mut tampered = real.clone();
        *tampered.frames.last_mut().unwrap() ^= 1;
        let mut beyond = real.clone();
        beyond.last_sequence += 1;
        beyond.head_sequence += 1;
        for (name, bad) in [("frames", tampered), ("sequence", beyond)] {
            // A stored object whose hash and checkpoint binding both check.
            let bytes = bad.to_bytes();
            let mut checkpoint = path[1].clone();
            checkpoint.segment_sha256 = sha_hex(&bytes);
            checkpoint.segment_bytes = bytes.len() as u64;
            checkpoint.sequence = bad.last_sequence;
            env.data
                .set_raw(&object(&checkpoint.segment_sha256), &bytes);
            let failing = copy(&format!("{name}.vlite"));
            let Err(error) = apply(&[path[0].clone(), checkpoint], open(&failing), 1) else {
                panic!("{name}: the failing batch was applied");
            };
            assert!(
                error
                    .message
                    .starts_with("the archived segments do not extend the baseline"),
                "{name}: {}",
                error.message
            );
            assert!(std::fs::read(&failing).unwrap() == first, "{name}");
            // It reopens at the first batch's checkpoint and continues.
            let follower = open(&failing);
            assert_eq!(follower.applied_sequence(), path[0].sequence, "{name}");
            let follower = apply(&path[1..], follower, 1).unwrap();
            assert_eq!(follower.applied_sequence(), path[2].sequence, "{name}");
            drop(follower);
            assert!(std::fs::read(&failing).unwrap() == full, "{name}");
            let db = Database::open_encrypted(&failing, &key).unwrap();
            assert_eq!(db.get(2).unwrap().unwrap().payload, b"two");
            for id in 3..=5u64 {
                assert_eq!(
                    db.get(id).unwrap().unwrap().payload,
                    format!("record {id}").into_bytes()
                );
            }
            assert_eq!(db.revision(5).unwrap(), Some(path[2].sequence));
            db.close().unwrap();
        }
    }

    #[test]
    fn ha_append_uses_the_profile_verified_at_open() {
        let key = EncryptionKey::from_bytes([3; 32]);
        let mut env = setup_profile(Some(&key));
        env.archive.manifest.schema = HA_MANIFEST_SCHEMA.into();
        env.archive.manifest.manifest.encrypted = false;
        env.archive.manifest.manifest.database.header_sha256 = None;
        env.archive.manifest.check().unwrap();
        let names = env.data.names();
        let Err(HaArchiveError::Api(error)) = append(&env) else {
            panic!("append did not refuse the substituted manifest");
        };
        assert_eq!(error.message, "the opened HA head or manifest changed");
        assert_eq!(env.data.names(), names);
        assert_eq!(env.authority.read().unwrap(), env.observed);
    }

    #[test]
    fn ha_publication_rejects_mismatched_profile_key_or_source_before_writes() {
        let key = EncryptionKey::from_bytes([3; 32]);
        let wrong = EncryptionKey::from_bytes([5; 32]);
        let encrypted = setup_profile(Some(&key));
        let plain = setup();
        for (env, expected_key) in [(&encrypted, Some(&key)), (&plain, None)] {
            let mut manifest = env.archive.manifest.clone();
            manifest.manifest.set_id = new_set_id(1_700_000_001_000).unwrap();
            let publish = |manifest: &HaManifest, uploads: &[Upload], key| {
                env.sets.publish_ha_with_key(
                    &env.authority,
                    &env.claim,
                    manifest,
                    uploads,
                    3,
                    &fake::open,
                    key,
                )
            };
            let names = env.data.names();
            assert!(publish(&manifest, &env.uploads, Some(&wrong)).is_err());
            if expected_key.is_some() {
                assert!(publish(&manifest, &env.uploads, None).is_err());
                let mut bad = manifest.clone();
                bad.manifest.database.header_sha256 = Some("0".repeat(64));
                assert!(publish(&bad, &env.uploads, expected_key).is_err());
                bad.manifest.database.header_sha256 = None;
                assert!(parse_ha_manifest(&encode(&bad).unwrap()).is_err());
                let mut bad = manifest.clone();
                bad.manifest.database.crc32 ^= 1;
                assert!(publish(&bad, &env.uploads, expected_key).is_err());
                assert!(
                    manifest
                        .manifest
                        .check(&manifest.manifest.set_id, INSTALL)
                        .is_err()
                );
            }
            let mut bad = manifest.clone();
            bad.schema = if expected_key.is_some() {
                HA_MANIFEST_SCHEMA
            } else {
                HA_ENCRYPTED_MANIFEST_SCHEMA
            }
            .into();
            assert!(parse_ha_manifest(&encode(&bad).unwrap()).is_err());
            assert!(publish(&bad, &env.uploads, expected_key).is_err());
            let other = if expected_key.is_some() {
                &plain
            } else {
                &encrypted
            };
            let mut wrong_payload = manifest.clone();
            wrong_payload.manifest.objects = other.archive.manifest.manifest.objects.clone();
            assert!(publish(&wrong_payload, &other.uploads, expected_key).is_err());
            assert_eq!(env.data.names(), names);
            assert!(
                env.meta
                    .raw(&env.sets.record_key(&manifest.manifest.set_id))
                    .is_none()
            );
            assert_eq!(env.authority.read().unwrap(), env.observed);
            publish(&manifest, &env.uploads, expected_key).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let pin = plain
            .sets
            .pin(&plain.archive.set_id, "fetch", PinKind::Operation, 4)
            .unwrap();
        assert!(
            plain
                .sets
                .fetch_with_key(
                    &plain.archive.set_id,
                    &pin.id,
                    dir.path(),
                    MAX_DATABASE_BYTES,
                    Some(&key)
                )
                .is_err()
        );
        let fetched = plain
            .sets
            .fetch(&plain.archive.set_id, &pin.id, dir.path())
            .unwrap();
        assert!(
            plain
                .sets
                .follow_archive_ha(
                    &fetched.record,
                    &fetched.manifest,
                    &encrypted.dir.path().join("snapshot.vlite"),
                    &plain.archive.head
                )
                .is_err()
        );
        assert!(
            plain
                .sets
                .restore_ha_head_with_key(&fetched, dir.path(), &plain.archive.head, Some(&key))
                .is_err()
        );
        assert!(
            plain
                .sets
                .follow_archive_ha_with_key(
                    &fetched.record,
                    &fetched.manifest,
                    &fetched.database,
                    &plain.archive.head,
                    Some(&key),
                    MAX_DATABASE_BYTES,
                )
                .is_err()
        );
    }

    #[test]
    fn ha_published_baseline_appends_and_reopens() {
        let env = setup();
        let baseline = env.observed.record.head.as_ref().unwrap();
        assert_eq!(&env.archive.head, baseline);
        assert_eq!(
            baseline.manifest_sha256,
            sha_hex(&encode(&env.archive.manifest).unwrap())
        );
        assert!(baseline.index_sha256.is_none());
        let first = append(&env).unwrap();
        let sets = Sets::new(env.meta.clone(), env.data.clone(), false, PREFIX.into());
        let archive = sets.open_archive_ha(&env.authority, &env.claim).unwrap();
        assert_eq!(archive.checkpoints(), std::slice::from_ref(&first));
        assert_eq!(archive.next_base(), env.segment.last_sequence);
        let index = archive.index.as_ref().unwrap();
        assert_eq!(&index.prior_head, baseline);
        assert_eq!(index.prior_head_sha256, ha_head_digest(baseline).unwrap());
        assert_eq!(
            archive.head.index_sha256.as_ref().unwrap(),
            &sha_hex(&encode(index).unwrap())
        );
        let mut database = Database::open(env.dir.path().join("source.vlite")).unwrap();
        database.put(3, &[0.0, 0.0, 1.0], b"three").unwrap();
        let segment = database
            .export_log(archive.next_base(), MAX_SEGMENT_BYTES)
            .unwrap();
        database.close().unwrap();
        let second = sets
            .append_checkpoint_ha(
                &archive,
                &segment,
                &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                3,
                &fake::open,
                &env.authority,
                &env.claim,
            )
            .unwrap();
        let reopened = sets.open_archive_ha(&env.authority, &env.claim).unwrap();
        assert_eq!(reopened.checkpoints(), &[first, second]);
        assert_eq!(reopened.manifest, env.archive.manifest);
        let index = reopened.index.as_ref().unwrap();
        assert_eq!(index.authority, reopened.manifest.authority);
        assert_eq!(index.prior_head, archive.head);
        assert_eq!(
            index.prior_head_sha256,
            ha_head_digest(&archive.head).unwrap()
        );
        let (resolved, record, manifest) =
            sets.resolve_ha_baseline(&env.authority).unwrap().unwrap();
        assert_eq!(resolved.record.head.as_ref(), Some(&reopened.head));
        assert_eq!(record.set_id, env.archive.set_id);
        assert_eq!(manifest, env.archive.manifest);
        assert!(env.data.raw(&sets.archive_key(&record.set_id)).is_none());
        assert!(sets.open_archive(&record.set_id).is_err());
    }

    #[test]
    fn ha_restore_stops_at_frozen_head_and_checks_baseline_identity() {
        let env = setup();
        append(&env).unwrap();
        let frozen = env.authority.read().unwrap().record.head.unwrap();
        let archive = env.sets.open_archive_ha_at(&frozen).unwrap();
        let mut database = Database::open(env.dir.path().join("source.vlite")).unwrap();
        database.put(3, &[0.0, 0.0, 1.0], b"three").unwrap();
        let segment = database
            .export_log(archive.next_base(), MAX_SEGMENT_BYTES)
            .unwrap();
        database.close().unwrap();
        env.sets
            .append_checkpoint_ha(
                &archive,
                &segment,
                &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                3,
                &fake::open,
                &env.authority,
                &env.claim,
            )
            .unwrap();
        let pin = env
            .sets
            .pin(&archive.set_id, "restore", PinKind::Operation, 4)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut fetched = env
            .sets
            .fetch(&archive.set_id, &pin.id, dir.path())
            .unwrap();
        let original = fetched.record.manifest_sha256.clone();
        fetched.record.manifest_sha256 = "e".repeat(64);
        assert!(
            env.sets
                .replay_archive_ha(&fetched, ArchiveTarget::Latest, dir.path(), &frozen,)
                .is_err()
        );
        fetched.record.manifest_sha256 = original;
        let original = fetched.manifest.source_lineage.clone();
        fetched.manifest.source_lineage = Some("f".repeat(16));
        assert!(
            env.sets
                .replay_archive_ha(&fetched, ArchiveTarget::Latest, dir.path(), &frozen,)
                .is_err()
        );
        fetched.manifest.source_lineage = original;
        let replayed = env
            .sets
            .restore_ha_head(&fetched, dir.path(), &frozen)
            .unwrap()
            .unwrap();
        assert_eq!(replayed.checkpoint.sequence, frozen.sequence);
        assert_eq!(replayed.verification.inspection.commits, frozen.sequence);
        let database = Database::open_read_only(&fetched.database).unwrap();
        assert!(database.get(2).unwrap().is_some());
        assert!(database.get(3).unwrap().is_none());
        database.close().unwrap();
    }

    #[test]
    fn ha_restore_head_accepts_only_the_verified_baseline_without_checkpoints() {
        let env = setup();
        let head = &env.archive.head;
        let pin = env
            .sets
            .pin(&head.set_id, "restore", PinKind::Operation, 4)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let fetched = env.sets.fetch(&head.set_id, &pin.id, dir.path()).unwrap();
        assert!(
            env.sets
                .restore_ha_head(&fetched, dir.path(), head)
                .unwrap()
                .is_none()
        );
        std::fs::write(&fetched.database, b"tampered baseline").unwrap();
        assert!(
            env.sets
                .restore_ha_head(&fetched, dir.path(), head)
                .is_err()
        );
    }

    #[test]
    fn ha_off_wire_and_archive_unchanged() {
        let checkpoint = Checkpoint {
            sequence: 12,
            base_sequence: 10,
            segment_sha256: "segment".into(),
            segment_bytes: 123,
            bundle_sha256: "bundle".into(),
            bundle_bytes: 456,
            chain_sha256: "chain".into(),
            captured_unix_ms: 789,
        };
        assert_eq!(
            serde_json::to_vec(&checkpoint).unwrap(),
            br#"{"sequence":12,"base_sequence":10,"segment_sha256":"segment","segment_bytes":123,"bundle_sha256":"bundle","bundle_bytes":456,"chain_sha256":"chain","captured_unix_ms":789}"#
        );
        let index = Index {
            schema: ARCHIVE_SCHEMA.into(),
            set_id: "set".into(),
            installation_id: "install".into(),
            source_lineage: "lineage".into(),
            header_sha256: "header".into(),
            baseline_sequence: 10,
            baseline_sha256: "database".into(),
            checkpoints: vec![checkpoint],
        };
        assert_eq!(
            serde_json::to_vec(&index).unwrap(),
            br#"{"schema":"vlite.cloud-backup-archive/1","set_id":"set","installation_id":"install","source_lineage":"lineage","header_sha256":"header","baseline_sequence":10,"baseline_sha256":"database","checkpoints":[{"sequence":12,"base_sequence":10,"segment_sha256":"segment","segment_bytes":123,"bundle_sha256":"bundle","bundle_bytes":456,"chain_sha256":"chain","captured_unix_ms":789}]}"#
        );
    }

    #[test]
    fn ha_index_refused_by_legacy_parser() {
        let env = setup();
        let checkpoint = append(&env).unwrap();
        let archive = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        let index = archive.index.as_ref().unwrap();
        let bytes = encode(index).unwrap();
        assert!(decode::<Index>("index", &bytes).is_err());
        assert!(decode::<Checkpoint>("checkpoint", &encode(&checkpoint).unwrap()).is_err());
        assert_eq!(parse_ha_index(&bytes).unwrap(), *index);
        let mut value = serde_json::to_value(index).unwrap();
        value["extra"] = serde_json::json!(true);
        assert!(parse_ha_index(&serde_json::to_vec(&value).unwrap()).is_err());
        let mut value = serde_json::to_value(index).unwrap();
        value["checkpoints"][0]["extra"] = serde_json::json!(true);
        assert!(parse_ha_index(&serde_json::to_vec(&value).unwrap()).is_err());
        // Even a misleading legacy pointer cannot make the legacy opener
        // accept either the HA manifest or the HA index.
        env.data
            .set_raw(&env.sets.archive_key(&archive.set_id), &bytes);
        assert!(env.sets.open_archive(&archive.set_id).is_err());
    }

    #[test]
    fn ha_chain_is_domain_separated_from_legacy() {
        let identity = HaIdentity {
            writer_id: "a".repeat(32),
            epoch: 1,
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
        };
        let previous = "b".repeat(64);
        let segment = "c".repeat(64);
        let tip = ha_chain(&previous, &identity, 10, 12, &segment);
        assert_ne!(tip, chain(&previous, &segment, 12));
        let mut changed = identity.clone();
        changed.epoch += 1;
        assert_ne!(tip, ha_chain(&previous, &changed, 10, 12, &segment));
        changed = identity.clone();
        changed.writer_id = "d".repeat(32);
        assert_ne!(tip, ha_chain(&previous, &changed, 10, 12, &segment));
        assert_ne!(tip, ha_chain(&"d".repeat(64), &identity, 10, 12, &segment));
        assert_ne!(tip, ha_chain(&previous, &identity, 11, 12, &segment));
        assert_ne!(tip, ha_chain(&previous, &identity, 10, 13, &segment));
        assert_ne!(tip, ha_chain(&previous, &identity, 10, 12, &"d".repeat(64)));
    }

    #[test]
    fn head_epoch_bump_invalidates_old_etag() {
        let env = setup();
        let authority = env.authority.clone();
        let current = env.observed.clone();
        env.meta.hook(Op::Put, AUTHORITY_KEY, move || {
            let prepared = authority
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
            authority.claim(&prepared, 3).unwrap();
        });
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Authority(AuthorityError::Fenced {
                observed_epoch: 2
            }))
        ));
        let current = env.authority.read().unwrap();
        assert_eq!(current.record.phase, Phase::Recovering);
        assert_eq!(current.record.base.as_ref(), Some(&env.archive.head));
        assert!(current.record.head.is_none());
        assert!(env.archive.checkpoints().is_empty());
        assert!(
            env.data
                .raw(&env.sets.archive_key(&env.archive.set_id))
                .is_none()
        );
    }

    #[test]
    fn ha_epoch_bump_during_bundle_preparation_does_not_publish() {
        let env = setup();
        let successor = std::cell::RefCell::new(None);
        let result = env.sets.append_checkpoint_ha(
            &env.archive,
            &env.segment,
            &|chain| {
                let prepared = env
                    .authority
                    .prepare_transfer(
                        &env.observed,
                        env.claim.epoch,
                        &env.observed.record.revision,
                    )
                    .unwrap();
                let (_, observed) = env.authority.claim(&prepared, 3).unwrap();
                successor.replace(Some(observed));
                Ok(bundle_bytes(&env.archive.manifest.manifest, chain))
            },
            2,
            &fake::open,
            &env.authority,
            &env.claim,
        );
        assert!(matches!(
            result,
            Err(HaArchiveError::Authority(AuthorityError::Fenced {
                observed_epoch: 2
            }))
        ));
        let current = env.authority.read().unwrap();
        assert_eq!(Some(&current), successor.borrow().as_ref());
        assert!(current.record.head.is_none());
        assert_eq!(current.record.base.as_ref(), Some(&env.archive.head));
        assert!(env.archive.checkpoints().is_empty());
        assert!(
            env.sets
                .resolve_ha_baseline(&env.authority)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn head_unknown_commit_requires_exact_reference() {
        let env = setup();
        env.meta.fault(Op::Put, AUTHORITY_KEY, Fault::After, 0, 1);
        let checkpoint = append(&env).unwrap();
        let current = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        assert_eq!(current.checkpoints(), &[checkpoint]);
        assert!(
            env.data
                .raw(&env.sets.archive_key(&env.archive.set_id))
                .is_none()
        );

        let env = setup();
        env.meta.fault(Op::Put, AUTHORITY_KEY, Fault::Before, 0, 1);
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Authority(AuthorityError::HeadMoved(_)))
        ));
        assert_eq!(env.authority.read().unwrap(), env.observed);
        assert!(env.archive.checkpoints().is_empty());

        let env = setup();
        // Change just the immutable reference on ambiguous readback, retaining
        // the same writer, epoch and sequence. It must not count as success.
        env.meta.fault(Op::Put, AUTHORITY_KEY, Fault::After, 0, 1);
        let meta = env.meta.clone();
        env.data.hook(Op::Put, "/objects/", move || {
            let target = meta.clone();
            meta.hook(Op::Get, AUTHORITY_KEY, move || {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&target.raw(AUTHORITY_KEY).unwrap()).unwrap();
                value["head"]["index_sha256"] = serde_json::json!("e".repeat(64));
                target.set_raw(AUTHORITY_KEY, &serde_json::to_vec(&value).unwrap());
            });
        });
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Authority(AuthorityError::HeadMoved(_)))
        ));
        assert!(env.archive.checkpoints().is_empty());

        let env = setup();
        env.meta.fault(Op::Put, AUTHORITY_KEY, Fault::After, 0, 1);
        env.meta.fault(Op::Get, AUTHORITY_KEY, Fault::Before, 1, 1);
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Authority(AuthorityError::Unresolved))
        ));
        assert!(env.archive.checkpoints().is_empty());
    }

    #[test]
    fn head_moved_same_writer_requires_rebase() {
        let env = setup();
        let rival = Sets::new(env.meta.clone(), env.data.clone(), false, PREFIX.into());
        let authority = env.authority.clone();
        let claim = env.claim.clone();
        let segment = env.segment.to_bytes();
        env.meta.hook(Op::Put, AUTHORITY_KEY, move || {
            let archive = rival.open_archive_ha(&authority, &claim).unwrap();
            rival
                .append_checkpoint_ha(
                    &archive,
                    &LogSegment::from_bytes(&segment).unwrap(),
                    &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                    99,
                    &fake::open,
                    &authority,
                    &claim,
                )
                .unwrap();
        });
        let Err(HaArchiveError::Authority(AuthorityError::HeadMoved(observed))) = append(&env)
        else {
            panic!("a same-writer head CAS loser must explicitly rebase");
        };
        assert_eq!(observed, env.authority.read().unwrap());
        assert_eq!(
            observed.record.writer_id.as_ref(),
            Some(&env.claim.writer_id)
        );
        let current = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        assert_eq!(current.checkpoints().len(), 1);
        assert_eq!(current.checkpoints()[0].checkpoint.captured_unix_ms, 99);
        assert!(env.archive.checkpoints().is_empty());
        let names = env.data.names();
        let error = append(&env).unwrap_err();
        assert!(matches!(
            error,
            HaArchiveError::Authority(AuthorityError::HeadMoved(_))
        ));
        let api = ApiError::from(error);
        assert_eq!(api.status, StatusCode::CONFLICT);
        assert_eq!(api.code, "writer_rebase_required");
        assert_eq!(env.data.names(), names);
    }

    #[test]
    fn index_check_rejects_epoch_regression_and_writer_mismatch() {
        let env = setup();
        append(&env).unwrap();
        let archive = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        let mut database = Database::open(env.dir.path().join("source.vlite")).unwrap();
        database.put(3, &[0.0, 0.0, 1.0], b"three").unwrap();
        let segment = database
            .export_log(archive.next_base(), MAX_SEGMENT_BYTES)
            .unwrap();
        database.close().unwrap();
        env.sets
            .append_checkpoint_ha(
                &archive,
                &segment,
                &|chain| Ok(bundle_bytes(&archive.manifest.manifest, chain)),
                3,
                &fake::open,
                &env.authority,
                &env.claim,
            )
            .unwrap();
        let archive = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        let index = archive.index.as_ref().unwrap();
        let check =
            |index: &HaIndex| index.check(&archive.set_id, &archive.manifest, &archive.head);
        check(index).unwrap();
        let mut bad = index.clone();
        bad.checkpoints[1].authority.epoch = 0;
        assert!(check(&bad).is_err());
        let mut bad = index.clone();
        bad.checkpoints[1].authority.writer_id = "f".repeat(32);
        assert!(check(&bad).is_err());
        let mut bad = index.clone();
        bad.authority.writer_id = "f".repeat(32);
        assert!(check(&bad).is_err());
        let mut bad = index.clone();
        bad.prior_head_sha256 = "f".repeat(64);
        assert!(check(&bad).is_err());
        let mut bad = index.clone();
        bad.prior_head.index_sha256 = Some("f".repeat(64));
        assert!(check(&bad).is_err());
        for field in [
            "epoch",
            "set_id",
            "manifest_sha256",
            "sequence",
            "chain_sha256",
        ] {
            let mut value = serde_json::to_value(index).unwrap();
            value["prior_head"][field] = match field {
                "epoch" | "sequence" => serde_json::json!(999),
                "set_id" => serde_json::json!("another-set"),
                _ => serde_json::json!("f".repeat(64)),
            };
            let mut bad: HaIndex = serde_json::from_value(value).unwrap();
            bad.prior_head_sha256 = ha_head_digest(&bad.prior_head).unwrap();
            assert!(check(&bad).is_err(), "{field}");
        }
        let mut bad = index.clone();
        bad.checkpoints[1].checkpoint.chain_sha256 = chain(
            &bad.checkpoints[0].checkpoint.chain_sha256,
            &bad.checkpoints[1].checkpoint.segment_sha256,
            bad.checkpoints[1].checkpoint.sequence,
        );
        assert!(check(&bad).is_err());
        for (field, value) in [
            ("scope_id", serde_json::json!("another-scope")),
            ("lineage", serde_json::json!("fedcba9876543210")),
        ] {
            let mut value_index = serde_json::to_value(index).unwrap();
            value_index["checkpoints"][1]["authority"][field] = value;
            let bad: HaIndex = serde_json::from_value(value_index).unwrap();
            assert!(check(&bad).is_err());
        }
        let mut bad = index.clone();
        bad.checkpoints[0].checkpoint.segment_bytes = MAX_SEGMENT_BYTES as u64 + 1;
        assert!(check(&bad).is_err());
        let mut bad = index.clone();
        bad.checkpoints[0].checkpoint.bundle_bytes = recovery_bundle::MAX_BYTES + 1;
        assert!(check(&bad).is_err());
    }

    #[test]
    fn ha_checkpoint_bundle_still_checked() {
        let env = setup();
        let original = env.data.names();
        for field in [
            "installation_id",
            "source_lineage",
            "database_sha256",
            "policy",
            "memory",
        ] {
            let bundle = |chain: &str| {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&bundle_bytes(&env.archive.manifest.manifest, chain))
                        .unwrap();
                match field {
                    "installation_id" => value[field] = serde_json::json!("other"),
                    "source_lineage" => value[field] = serde_json::json!("fedcba9876543210"),
                    "database_sha256" => value[field] = serde_json::json!("f".repeat(64)),
                    "policy" => value[field]["revision_unix_ms"] = serde_json::json!(77),
                    "memory" => {
                        value["schema"] = serde_json::json!(recovery_bundle::SCHEMA_V2);
                        value["memory_bindings"] = serde_json::json!({});
                    }
                    _ => unreachable!(),
                }
                Ok(serde_json::to_vec(&value).unwrap())
            };
            assert!(
                env.sets
                    .append_checkpoint_ha(
                        &env.archive,
                        &env.segment,
                        &bundle,
                        2,
                        &fake::open,
                        &env.authority,
                        &env.claim,
                    )
                    .is_err(),
                "{field}"
            );
        }
        assert!(
            env.sets
                .append_checkpoint_ha(
                    &env.archive,
                    &env.segment,
                    &|_| Ok(vec![b' '; recovery_bundle::MAX_BYTES as usize + 1]),
                    2,
                    &fake::open,
                    &env.authority,
                    &env.claim,
                )
                .is_err()
        );
        assert_eq!(env.data.names(), original);
        assert_eq!(env.authority.read().unwrap(), env.observed);
        append(&env).unwrap();
    }

    #[test]
    fn ha_open_uses_exact_authority_index_and_checks_hash() {
        let env = setup();
        append(&env).unwrap();
        let current = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        env.data
            .set_raw(&env.sets.archive_key(&current.set_id), b"not an index");
        let reopened = env
            .sets
            .open_archive_ha(&env.authority, &env.claim)
            .unwrap();
        assert_eq!(reopened.head, current.head);
        assert_eq!(reopened.checkpoints(), current.checkpoints());
        let key = env
            .sets
            .object_key(&current.set_id, current.head.index_sha256.as_ref().unwrap());
        env.data.set_raw(&key, b"{}");
        assert!(
            env.sets
                .open_archive_ha(&env.authority, &env.claim)
                .is_err()
        );
        assert!(env.sets.resolve_ha_baseline(&env.authority).is_err());
    }

    #[test]
    fn ha_append_requires_serving_and_authorization() {
        let env = setup();
        let names = env.data.names();
        let denied = || Err(conflict("test_denied", "publication stopped"));
        assert!(
            env.sets
                .append_checkpoint_ha(
                    &env.archive,
                    &env.segment,
                    &|chain| Ok(bundle_bytes(&env.archive.manifest.manifest, chain)),
                    2,
                    &denied,
                    &env.authority,
                    &env.claim,
                )
                .is_err()
        );
        assert_eq!(env.data.names(), names);
        assert_eq!(env.authority.read().unwrap(), env.observed);
        let mut current = env.observed.record.clone();
        current.phase = Phase::Recovering;
        current.head = None;
        env.meta.set_raw(AUTHORITY_KEY, &encode(&current).unwrap());
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Authority(AuthorityError::Invalid))
        ));
        assert_eq!(env.data.names(), names);
    }

    #[test]
    fn legacy_append_refuses_an_oversized_segment_before_uploading() {
        let env = setup();
        let archive = Archive {
            set_id: env.archive.set_id.clone(),
            manifest: env.archive.manifest.manifest.clone(),
            database_sha256: String::new(),
            index: None,
        };
        let mut segment = env.segment.clone();
        segment.base_sequence = archive.next_base();
        segment.last_sequence = segment.base_sequence + 1;
        segment.head_sequence = segment.last_sequence;
        segment.frames = vec![0; MAX_SEGMENT_BYTES - segment.header.len() - 84 + 1];
        assert_eq!(segment.to_bytes().len(), MAX_SEGMENT_BYTES + 1);
        let names = env.data.names();
        let error = env
            .sets
            .append_checkpoint(
                &archive,
                &segment,
                &|_: &str| -> Result<Vec<u8>, ApiError> {
                    panic!("a refused segment needs no bundle")
                },
                2,
                &|| Ok(()),
            )
            .unwrap_err();
        assert_eq!(error.code, "pitr_delta_too_large");
        assert_eq!(env.data.names(), names, "nothing is uploaded");
    }

    #[test]
    fn ha_uploads_require_readback_and_final_authorization() {
        for skip in 0..3 {
            let env = setup();
            env.data.fault(Op::Get, "/objects/", Fault::Refuse, skip, 1);
            assert!(append(&env).is_err());
            assert_eq!(env.authority.read().unwrap(), env.observed);
            assert!(env.archive.checkpoints().is_empty());
        }
        let env = setup();
        let bytes = env.segment.to_bytes();
        let key = env.sets.object_key(&env.archive.set_id, &sha_hex(&bytes));
        env.data.set_raw(&key, &vec![b'?'; bytes.len()]);
        assert!(matches!(
            append(&env),
            Err(HaArchiveError::Api(error)) if error.code == "cloud_object_conflict"
        ));
        assert_eq!(env.authority.read().unwrap(), env.observed);

        let env = setup();
        let calls = std::cell::Cell::new(0);
        let authorize = || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Ok(())
            } else {
                Err(conflict("test_denied", "publication stopped"))
            }
        };
        assert!(
            env.sets
                .append_checkpoint_ha(
                    &env.archive,
                    &env.segment,
                    &|chain| Ok(bundle_bytes(&env.archive.manifest.manifest, chain)),
                    2,
                    &authorize,
                    &env.authority,
                    &env.claim,
                )
                .is_err()
        );
        assert_eq!(calls.get(), 2);
        assert_eq!(env.authority.read().unwrap(), env.observed);
        assert!(
            env.data
                .raw(&env.sets.archive_key(&env.archive.set_id))
                .is_none()
        );
    }
}
