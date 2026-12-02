//! DD-009 decision 22: a restore payload write that fails with a real
//! `StorageFull`, in test and `ha-fault-barriers` builds only (a test-only
//! feature, never in a release). The `occurrence`-th write of a phase under
//! an armed directory fails once, through the same error mapping a full
//! volume takes, and the injection is then spent. An injection changes no
//! path, authority record, witness or fence; it only fails that write.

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
}

static ARMED: Mutex<Vec<Armed>> = Mutex::new(Vec::new());

fn armed() -> MutexGuard<'static, Vec<Armed>> {
    ARMED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Arms the `occurrence`-th (1-based) `phase` write under `dir`, once. A
/// directory holds at most one injection per phase. Outside tests only the
/// S2d `inject-storage-full` control command arms an injection.
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) fn arm(dir: &Path, phase: Phase, occurrence: u64) -> Result<(), String> {
    if occurrence == 0 {
        return Err("storage_full_invalid: the write occurrence is 1-based".into());
    }
    let mut armed = armed();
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

/// Counts one `phase` write at `path`, and fails the armed occurrence with
/// `StorageFull`, which spends its injection.
pub(in crate::server) fn write(path: &Path, phase: Phase) -> std::io::Result<()> {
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
    armed.remove(index);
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
}
