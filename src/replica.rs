//! Read replicas: a follower that replays a primary's committed log segments.
//!
//! The follower's file is a byte-identical prefix of the primary log (same
//! lineage, same encryption descriptor), so it can be opened, verified and
//! backed up with the normal tools, and promoted to a primary. Segments come
//! from `Database::export_log` (live primary, in process) or
//! `maintenance::export_log_segment` (closed or copied log files).

use crate::crypto::EncryptionKey;
use crate::logops::{LogSegment, export_log_segment};
use crate::{Database, Error, Result};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) mod apply_phases;

/// Replication progress. `lag` is `primary_head - applied_sequence`. Only
/// accepted segments update the primary head; lag starts at zero on reopen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplicaStatus {
    pub lineage: u64,
    pub applied_sequence: u64,
    pub primary_head: u64,
    pub lag: u64,
}

/// A read-only follower. Reads go through `db()`, which exposes only `&Database`
/// (every write needs `&mut`); the `put`/`delete`/`write_batch` methods here
/// exist to give a clear `ReadOnlyReplica` error.
///
/// Applying a segment appends its frames, fsyncs, and replays the whole file,
/// so one apply costs O(database size) and drops in-memory ANN indexes; batch
/// commits into larger segments for large databases.
pub struct ReplicaFollower {
    path: PathBuf,
    key: Option<EncryptionKey>,
    db: Database,
    primary_head: u64,
}

impl ReplicaFollower {
    /// Bootstraps a follower from the first segment of a primary
    /// (`base_sequence == 0`, which carries the file header). The destination
    /// must not exist.
    pub fn create(
        path: impl AsRef<Path>,
        segment: &LogSegment,
        key: Option<&EncryptionKey>,
    ) -> Result<Self> {
        let path = path.as_ref();
        if segment.base_sequence != 0 {
            return Err(Error::ReplicaDiverged(
                "bootstrap segment must start at revision 0",
            ));
        }
        Self::check_range(segment)?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let written = file
            .write_all(&segment.header)
            .and_then(|()| file.write_all(&segment.frames))
            .and_then(|()| file.sync_all());
        drop(file);
        let opened = written
            .map_err(Error::from)
            .and_then(|()| Self::open_complete(path, key))
            .and_then(|follower| {
                if follower.db.sequence == segment.last_sequence
                    && follower.db.lineage == Some(segment.lineage)
                {
                    Ok(follower)
                } else {
                    Err(Error::ReplicaDiverged("bootstrap segment is inconsistent"))
                }
            });
        match opened {
            Ok(mut follower) => {
                follower.primary_head = segment.head_sequence;
                Ok(follower)
            }
            Err(error) => {
                let _ = std::fs::remove_file(path);
                Err(error)
            }
        }
    }

    /// Opens an existing follower file or a byte copy of a primary
    /// (`maintenance::backup` keeps the lineage). An incomplete tail left by a
    /// crash during apply is discarded: it is unacknowledged replica data the
    /// primary still has.
    ///
    /// Graph-enabled followers replay graph frames like any other commit
    /// (REQ-054, LEG-014). Followers stay in `Durability::Full`: every applied
    /// segment is synced before it is acknowledged.
    pub fn open(path: impl AsRef<Path>, key: Option<&EncryptionKey>) -> Result<Self> {
        let path = path.as_ref();
        match Self::open_complete(path, key) {
            Err(Error::IncompleteTail { .. }) => {
                match key {
                    Some(key) => Database::discard_incomplete_tail_encrypted(path, key)?,
                    None => Database::discard_incomplete_tail(path)?,
                };
                Self::open_complete(path, key)
            }
            other => other,
        }
    }

    // A newly received bootstrap must be complete, never repaired as a crashed apply.
    fn open_complete(path: &Path, key: Option<&EncryptionKey>) -> Result<Self> {
        let db = Database::open_inner(path, key)?;
        db.ensure_all_resident()?;
        if db.lineage.is_none() {
            return Err(Error::ChangeFeedRequiresUpgrade);
        }
        Ok(Self {
            path: path.to_path_buf(),
            key: key.cloned(),
            primary_head: db.sequence,
            db,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read-only view of the replicated database.
    pub fn db(&self) -> &Database {
        &self.db
    }

    pub fn applied_sequence(&self) -> u64 {
        self.db.sequence
    }

    pub fn status(&self) -> ReplicaStatus {
        let applied = self.db.sequence;
        ReplicaStatus {
            lineage: self.db.lineage.unwrap_or(0),
            applied_sequence: applied,
            primary_head: self.primary_head.max(applied),
            lag: self.primary_head.saturating_sub(applied),
        }
    }

    /// Applies the next segment in order. A segment that does not continue
    /// exactly from `applied_sequence`, belongs to another lineage or header,
    /// or fails any checksum, authentication or replay check is rejected and
    /// leaves the follower unchanged.
    pub fn apply(&mut self, segment: &LogSegment) -> Result<ReplicaStatus> {
        if self.admit(segment)? {
            self.db
                .replica_extend(&segment.frames, segment.last_sequence, self.key.as_ref())?;
        }
        self.primary_head = self.primary_head.max(segment.head_sequence);
        Ok(self.status())
    }

    /// [`ReplicaFollower::apply`] for a follower its caller gives up on
    /// failure: the same checks, append, sync and full replay, but the old
    /// in-memory state is dropped once the commits are synced, before the
    /// replay, so it is never held beside the rebuilt one. On failure the
    /// file is truncated back as `apply` does and the follower is dropped;
    /// reopening the file gives the follower it was.
    #[cfg_attr(not(feature = "server"), allow(dead_code))]
    pub(crate) fn apply_owned(mut self, segment: &LogSegment) -> Result<Self> {
        if self.admit(segment)? {
            self.db = self.db.replica_extend_owned(
                &segment.frames,
                segment.last_sequence,
                self.key.as_ref(),
            )?;
        }
        self.primary_head = self.primary_head.max(segment.head_sequence);
        Ok(self)
    }

    /// Checks the segment without publishing its head until replay succeeds.
    fn admit(&self, segment: &LogSegment) -> Result<bool> {
        let lineage = self.db.lineage.ok_or(Error::ChangeFeedRequiresUpgrade)?;
        if segment.lineage != lineage {
            return Err(Error::ReplicaDiverged("segment is from another lineage"));
        }
        if segment.base_sequence != self.db.sequence {
            return Err(Error::ReplicaDiverged(
                "segment does not continue from the applied revision",
            ));
        }
        Self::check_range(segment)?;
        self.check_header(&segment.header)?;
        Ok(!segment.is_empty())
    }

    /// File-shipping mode: reads a segment file written by `LogSegment::save`.
    pub fn apply_file(&mut self, segment_path: impl AsRef<Path>) -> Result<ReplicaStatus> {
        self.apply(&LogSegment::load(segment_path)?)
    }

    /// Same-machine tail of a closed or copied primary log: cuts the next
    /// segment from `primary_log` and applies it. A live primary holds an
    /// exclusive file lock; ship `Database::export_log` segments instead.
    pub fn sync_from_log(
        &mut self,
        primary_log: impl AsRef<Path>,
        max_bytes: usize,
    ) -> Result<ReplicaStatus> {
        let segment =
            export_log_segment(primary_log, self.key.as_ref(), self.db.sequence, max_bytes)?;
        self.apply(&segment)
    }

    /// Replicas are read-only.
    pub fn put(&mut self, _id: u64, _vector: &[f32], _payload: &[u8]) -> Result<u64> {
        Err(Error::ReadOnlyReplica)
    }

    pub fn delete(&mut self, _id: u64) -> Result<bool> {
        Err(Error::ReadOnlyReplica)
    }

    pub fn write_batch(&mut self, _operations: &[crate::Mutation]) -> Result<()> {
        Err(Error::ReadOnlyReplica)
    }

    /// Failover: turns the follower into a writable database. The replication
    /// link must already be stopped; the old primary must not be written again
    /// with the same lineage or the two histories diverge.
    pub fn promote(self) -> Database {
        self.db
    }

    fn check_range(segment: &LogSegment) -> Result<()> {
        if segment.last_sequence < segment.base_sequence
            || segment.last_sequence > segment.head_sequence
        {
            return Err(Error::ReplicaDiverged("invalid segment revision range"));
        }
        if segment.is_empty() != segment.frames.is_empty() {
            return Err(Error::ReplicaDiverged(
                "segment frames disagree with its revision range",
            ));
        }
        Ok(())
    }

    fn check_header(&self, header: &[u8]) -> Result<()> {
        let mut file = &self.db.file;
        let current =
            crate::format::read_log_header_with(&mut file, None, self.db.cipher.as_ref())?;
        if current.raw != header {
            return Err(Error::ReplicaDiverged(
                "segment header differs from follower",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CreateOptions;

    /// ITEM-010: `apply_owned` ends exactly where `apply` does, and a
    /// segment that fails only after its append leaves the follower's exact
    /// bytes, which reopen at the follower it was.
    #[test]
    fn owned_apply_matches_apply_and_a_failed_replay_truncates_back() {
        let key = EncryptionKey::from_bytes([5; 32]);
        let dir = tempfile::tempdir().unwrap();
        let options = CreateOptions {
            encryption: Some(key.clone()),
            commit_timestamps: true,
            ..Default::default()
        };
        let mut primary =
            Database::create_with_options(dir.path().join("primary.vlite"), 3, options).unwrap();
        primary.put(1, &[1.0, 0.0, 0.0], b"one").unwrap();
        let first = primary.export_log(0, usize::MAX).unwrap();
        let owned = dir.path().join("owned.vlite");
        let borrowed = dir.path().join("borrowed.vlite");
        ReplicaFollower::create(&owned, &first, Some(&key)).unwrap();
        let applied = first.last_sequence;
        primary.put(2, &[0.0, 1.0, 0.0], b"two").unwrap();
        primary.delete(1).unwrap();
        let next = primary.export_log(applied, usize::MAX).unwrap();
        assert!(!next.is_empty());
        let before = std::fs::read(&owned).unwrap();
        std::fs::write(&borrowed, &before).unwrap();
        let reopen = || ReplicaFollower::open(&owned, Some(&key)).unwrap();

        // Both pass every check before the append and fail its replay.
        let mut beyond = next.clone();
        beyond.last_sequence += 1;
        beyond.head_sequence = beyond.last_sequence;
        let mut tampered = next.clone();
        *tampered.frames.last_mut().unwrap() ^= 1;
        for failing in [&beyond, &tampered] {
            assert!(reopen().apply_owned(failing).is_err());
            assert_eq!(std::fs::read(&owned).unwrap(), before);
            let follower = reopen();
            assert_eq!(follower.applied_sequence(), applied);
            assert_eq!(follower.db().get(1).unwrap().unwrap().payload, b"one");
            assert!(follower.db().get(2).unwrap().is_none());
        }
        let mut other = next.clone();
        other.lineage ^= 1;
        assert!(matches!(
            reopen().apply_owned(&other),
            Err(Error::ReplicaDiverged(_))
        ));
        assert_eq!(std::fs::read(&owned).unwrap(), before);

        let at_head = primary.export_log(next.last_sequence, usize::MAX).unwrap();
        assert!(at_head.is_empty());
        let mut expected = ReplicaFollower::open(&borrowed, Some(&key)).unwrap();
        let status = expected.apply(&next).unwrap();
        let follower = reopen().apply_owned(&next).unwrap();
        assert_eq!(follower.status(), status);
        assert!(follower.db().get(1).unwrap().is_none());
        assert_eq!(follower.db().get(2).unwrap().unwrap().payload, b"two");
        assert_eq!(
            follower.db().revision(2).unwrap(),
            expected.db().revision(2).unwrap()
        );
        let follower = follower.apply_owned(&at_head).unwrap();
        assert_eq!(follower.status(), expected.apply(&at_head).unwrap());
        follower.promote().close().unwrap();
        expected.promote().close().unwrap();
        primary.close().unwrap();
        assert_eq!(
            std::fs::read(&owned).unwrap(),
            std::fs::read(&borrowed).unwrap()
        );
        let reopened = reopen();
        assert_eq!(reopened.status().applied_sequence, status.applied_sequence);
        assert_eq!(reopened.db().get(2).unwrap().unwrap().payload, b"two");
    }
}
