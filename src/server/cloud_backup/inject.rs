//! DD-009 decision 22: a restore payload write that fails with a real
//! `StorageFull`, in test and `ha-fault-barriers` builds only (a test-only
//! feature, never in a release). The `occurrence`-th write of a phase under
//! an armed directory fails once, through the same error mapping a full
//! volume takes, and the injection is then spent. An injection changes no
//! path, authority record, witness or fence; it only fails that write.
//!
//! S2d's `inject-storage-full` control command arms by attempt instead
//! ([`arm_attempt`]): a disposable writer's restore registers its attempt
//! and staging directory before its announcement and closes them when the
//! restore ends, so an attempt's injection is accepted exactly while its
//! payload writes can still happen.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

/// The restore writes an injection counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Phase {
    /// The downloaded database's bytes, written into the staging directory.
    DownloadWrite,
    /// Archived frames applied to the downloaded database.
    ReplayWrite,
}

struct Armed {
    dir: PathBuf,
    phase: Phase,
    occurrence: u64,
    seen: u64,
    /// Reports the injection's consumption, outside every lock here.
    consumed: Option<Box<dyn FnOnce() + Send>>,
}

/// One attempt's registered restore: its staging directory, whether the
/// restore has ended, and the phases armed by nonce (review F4: each once
/// until the restore ends, so a spent injection is never re-armed).
struct Registered {
    attempt: String,
    dir: PathBuf,
    closed: bool,
    armed: Vec<Phase>,
}

// Lock order: `REGISTERED`, then `ARMED`.
static ARMED: Mutex<Vec<Armed>> = Mutex::new(Vec::new());
static REGISTERED: Mutex<Vec<Registered>> = Mutex::new(Vec::new());

fn armed() -> MutexGuard<'static, Vec<Armed>> {
    ARMED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn registered() -> MutexGuard<'static, Vec<Registered>> {
    REGISTERED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Arms the `occurrence`-th (1-based) `phase` write under `dir`, once. A
/// directory holds at most one injection per phase. Outside tests only the
/// S2d `inject-storage-full` control command arms an injection, through
/// [`arm_attempt`].
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) fn arm(dir: &Path, phase: Phase, occurrence: u64) -> Result<(), String> {
    arm_with(&mut armed(), dir, phase, occurrence, None)
}

fn arm_with(
    armed: &mut Vec<Armed>,
    dir: &Path,
    phase: Phase,
    occurrence: u64,
    consumed: Option<Box<dyn FnOnce() + Send>>,
) -> Result<(), String> {
    if occurrence == 0 {
        return Err("storage_full_invalid: the write occurrence is 1-based".into());
    }
    if armed
        .iter()
        .any(|entry| entry.dir == dir && entry.phase == phase)
    {
        return Err("storage_full_conflict: this write is already armed".into());
    }
    armed.push(Armed {
        dir: dir.to_path_buf(),
        phase,
        occurrence,
        seen: 0,
        consumed,
    });
    Ok(())
}

/// Removes an unspent injection; true when one was armed.
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) fn disarm(dir: &Path, phase: Phase) -> bool {
    let mut armed = armed();
    let before = armed.len();
    armed.retain(|entry| entry.dir != dir || entry.phase != phase);
    armed.len() != before
}

/// Registers `attempt`'s restore staged in `dir`, before its announcement.
/// An attempt registers once: a second registration, even after its
/// restore ended, is a conflict.
pub(in crate::server) fn register(attempt: &str, dir: &Path) -> Result<(), String> {
    let mut registered = registered();
    if registered.iter().any(|entry| entry.attempt == attempt) {
        return Err("storage_full_conflict: this attempt's restore is already registered".into());
    }
    registered.push(Registered {
        attempt: attempt.to_owned(),
        dir: dir.to_path_buf(),
        closed: false,
        armed: Vec::new(),
    });
    Ok(())
}

/// Ends `attempt`'s registered restore: its unspent injections are removed,
/// and a later one is late. Returns how many were removed.
pub(in crate::server) fn close(attempt: &str) -> usize {
    let mut registered = registered();
    let Some(entry) = registered
        .iter_mut()
        .find(|entry| entry.attempt == attempt && !entry.closed)
    else {
        return 0;
    };
    entry.closed = true;
    let mut armed = armed();
    let before = armed.len();
    armed.retain(|injection| injection.dir != entry.dir);
    before - armed.len()
}

/// Arms the `occurrence`-th (1-based) `phase` write of `attempt`'s open
/// restore, under its registered staging directory, once; `consumed`
/// reports the failed write. Refuses an unregistered attempt
/// (`storage_full_mismatch`), an ended restore (`storage_full_late`), a
/// phase already armed for this attempt, even one whose injection was spent
/// (`storage_full_conflict`), and occurrence 0 (`storage_full_invalid`).
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) fn arm_attempt(
    attempt: &str,
    phase: Phase,
    occurrence: u64,
    consumed: Box<dyn FnOnce() + Send>,
) -> Result<(), String> {
    let mut registered = registered();
    let entry = registered
        .iter_mut()
        .find(|entry| entry.attempt == attempt)
        .ok_or_else(|| {
            "storage_full_mismatch: no restore of this attempt is registered".to_owned()
        })?;
    if entry.closed {
        return Err("storage_full_late: this attempt's restore has ended".into());
    }
    if entry.armed.contains(&phase) {
        return Err("storage_full_conflict: this attempt's write was already armed".into());
    }
    arm_with(&mut armed(), &entry.dir, phase, occurrence, Some(consumed))?;
    entry.armed.push(phase);
    Ok(())
}

/// Counts one `phase` write at `path`, and fails the armed occurrence with
/// `StorageFull`, which spends its injection and reports its consumption.
pub(in crate::server) fn write(path: &Path, phase: Phase) -> std::io::Result<()> {
    let consumed = {
        let mut armed = armed();
        let Some(index) = armed
            .iter()
            .position(|entry| entry.phase == phase && path.starts_with(&entry.dir))
        else {
            return Ok(());
        };
        armed[index].seen += 1;
        if armed[index].seen < armed[index].occurrence {
            return Ok(());
        }
        armed.remove(index).consumed
    };
    if let Some(consumed) = consumed {
        consumed();
    }
    Err(std::io::ErrorKind::StorageFull.into())
}

/// The download writer of a restore staged in `dir`: each write is one
/// [`Phase::DownloadWrite`] write.
pub(in crate::server) struct DownloadWriter<'a> {
    inner: &'a mut dyn Write,
    dir: &'a Path,
}

impl<'a> DownloadWriter<'a> {
    pub(in crate::server) fn new(inner: &'a mut dyn Write, dir: &'a Path) -> Self {
        Self { inner, dir }
    }
}

impl Write for DownloadWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        write(self.dir, Phase::DownloadWrite)?;
        self.inner.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_injection_fails_its_occurrence_once_under_its_directory_only() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("download");
        let inside = staged.join("database.vlite");
        assert!(arm(&staged, Phase::ReplayWrite, 0).is_err());
        arm(&staged, Phase::ReplayWrite, 2).unwrap();
        assert!(
            arm(&staged, Phase::ReplayWrite, 1).is_err(),
            "one per phase"
        );
        write(&inside, Phase::DownloadWrite).unwrap();
        write(&dir.path().join("elsewhere"), Phase::ReplayWrite).unwrap();
        write(&inside, Phase::ReplayWrite).unwrap();
        let full = write(&inside, Phase::ReplayWrite).unwrap_err();
        assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
        write(&inside, Phase::ReplayWrite).unwrap();
        assert!(!disarm(&staged, Phase::ReplayWrite), "spent");

        arm(&staged, Phase::DownloadWrite, 1).unwrap();
        let mut sink = Vec::new();
        let mut writer = DownloadWriter::new(&mut sink, &staged);
        let full = writer.write_all(b"payload").unwrap_err();
        assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
        writer.write_all(b"payload").unwrap();
        assert_eq!(sink, b"payload");
        arm(&staged, Phase::DownloadWrite, 1).unwrap();
        assert!(disarm(&staged, Phase::DownloadWrite));
        assert!(!disarm(&staged, Phase::DownloadWrite));
    }

    /// S2d `inject-storage-full` (decision 22(b)): an attempt's injection is
    /// armed by its nonce only while its registered restore is open, under
    /// that restore's staging directory. It fails one write of its phase
    /// there, and its consumption is reported once; that phase is never
    /// armed again for the attempt (review F4). The restore's end closes the
    /// attempt: an unspent injection is removed, and a later one is late.
    #[test]
    fn an_attempt_injection_is_armed_only_while_its_restore_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("download");
        let inside = staged.join("database.vlite");
        let attempt = "5e".repeat(16);
        let noop = || -> Box<dyn FnOnce() + Send> { Box::new(|| {}) };
        let refused = |result: Result<(), String>, code: &str| {
            let error = result.unwrap_err();
            assert!(error.starts_with(&format!("{code}: ")), "{error}");
        };
        refused(
            arm_attempt(&attempt, Phase::DownloadWrite, 1, noop()),
            "storage_full_mismatch",
        );
        register(&attempt, &staged).unwrap();
        refused(register(&attempt, &staged), "storage_full_conflict");
        refused(
            arm_attempt(&attempt, Phase::DownloadWrite, 0, noop()),
            "storage_full_invalid",
        );
        let (consumed, consumption) = std::sync::mpsc::channel();
        arm_attempt(
            &attempt,
            Phase::DownloadWrite,
            2,
            Box::new(move || consumed.send(()).unwrap()),
        )
        .unwrap();
        refused(
            arm_attempt(&attempt, Phase::DownloadWrite, 1, noop()),
            "storage_full_conflict",
        );
        write(&inside, Phase::DownloadWrite).unwrap();
        assert!(consumption.try_recv().is_err());
        let full = write(&inside, Phase::DownloadWrite).unwrap_err();
        assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
        consumption.try_recv().expect("the consumption is reported");
        write(&inside, Phase::DownloadWrite).unwrap();
        assert!(consumption.try_recv().is_err(), "once");
        refused(
            arm_attempt(&attempt, Phase::DownloadWrite, 1, noop()),
            "storage_full_conflict",
        );
        write(&inside, Phase::DownloadWrite).unwrap();
        arm_attempt(&attempt, Phase::ReplayWrite, 1, noop()).unwrap();
        assert_eq!(
            close(&attempt),
            1,
            "the unspent injection ends with the restore"
        );
        write(&inside, Phase::ReplayWrite).unwrap();
        refused(
            arm_attempt(&attempt, Phase::ReplayWrite, 1, noop()),
            "storage_full_late",
        );
        refused(register(&attempt, &staged), "storage_full_conflict");
        assert_eq!(close(&attempt), 0);
    }
}
