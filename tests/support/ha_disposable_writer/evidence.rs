//! Redaction of known secrets, the fail-closed secret scan of packaged
//! evidence, and durable JSON writes.

use super::{HarnessError, HarnessResult, Kind};
use serde_json::Value;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const SCAN_CHUNK: usize = 64 * 1024;

fn evidence(message: String) -> HarnessError {
    HarnessError::new(Kind::Evidence, message)
}

/// The secrets of one fixture: the emulator key and every control token, in
/// each form they could leak in. Debug output shows labels only.
#[derive(Clone, Default)]
pub struct SecretSet {
    needles: Vec<(String, Vec<u8>)>,
}

impl fmt::Debug for SecretSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretSet")
            .field("labels", &self.labels())
            .finish()
    }
}

/// What a scan covered: every regular file it read, by relative path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanReport {
    pub files: usize,
    pub directories: usize,
    pub bytes: u64,
    pub needles: usize,
    pub paths: Vec<String>,
}

impl SecretSet {
    /// Adds one form of a secret; empty and repeated forms are ignored.
    pub fn add(&mut self, label: impl Into<String>, bytes: Vec<u8>) {
        if !bytes.is_empty() && !self.needles.iter().any(|(_, known)| *known == bytes) {
            self.needles.push((label.into(), bytes));
        }
    }

    pub fn len(&self) -> usize {
        self.needles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.needles.is_empty()
    }

    pub fn labels(&self) -> Vec<String> {
        self.needles
            .iter()
            .map(|(label, _)| label.clone())
            .collect()
    }

    /// Replaces every occurrence of every secret; returns the text and the
    /// number of replacements.
    pub fn redact(&self, text: &str) -> (String, usize) {
        let mut bytes = text.as_bytes().to_vec();
        let mut hits = 0;
        for (label, needle) in &self.needles {
            if find(&bytes, needle).is_none() {
                continue;
            }
            let marker = format!("<redacted {label}>");
            let mut out = Vec::with_capacity(bytes.len());
            let mut rest = bytes.as_slice();
            while let Some(index) = find(rest, needle) {
                out.extend_from_slice(&rest[..index]);
                out.extend_from_slice(marker.as_bytes());
                rest = &rest[index + needle.len()..];
                hits += 1;
            }
            out.extend_from_slice(rest);
            bytes = out;
        }
        (String::from_utf8_lossy(&bytes).into_owned(), hits)
    }

    /// The label of the first secret in `bytes`.
    fn first_in(&self, bytes: &[u8]) -> Option<&str> {
        self.needles
            .iter()
            .find(|(_, needle)| find(bytes, needle).is_some())
            .map(|(label, _)| label.as_str())
    }

    fn longest(&self) -> usize {
        self.needles
            .iter()
            .map(|(_, needle)| needle.len())
            .max()
            .unwrap_or(0)
    }

    /// Streams `reader` through the scanner in chunks, keeping an overlap so
    /// a secret across a chunk boundary is still found.
    fn scan_reader(&self, mut reader: impl Read) -> std::io::Result<(u64, Option<&str>)> {
        let overlap = self.longest().saturating_sub(1);
        let mut window: Vec<u8> = Vec::with_capacity(SCAN_CHUNK + overlap);
        let mut chunk = vec![0u8; SCAN_CHUNK];
        let mut total = 0u64;
        loop {
            let count = match reader.read(&mut chunk) {
                Ok(0) => return Ok((total, None)),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            total += count as u64;
            window.extend_from_slice(&chunk[..count]);
            if let Some(label) = self.first_in(&window) {
                return Ok((total, Some(label)));
            }
            let keep = window.len().min(overlap);
            window.drain(..window.len() - keep);
        }
    }

    /// Demonstrates that the scanner finds every needle, including one split
    /// across a chunk boundary, and passes a clean canary. A scan that cannot
    /// be demonstrated must not pass.
    pub fn self_check(&self) -> HarnessResult<()> {
        if self.needles.is_empty() {
            return Err(evidence(
                "the secret scan cannot be demonstrated: it has nothing to look for".into(),
            ));
        }
        let filler = |length: usize| vec![b'.'; length];
        for (label, needle) in &self.needles {
            let mut canary = filler(SCAN_CHUNK - needle.len() / 2 - 1);
            canary.extend_from_slice(needle);
            canary.extend_from_slice(&filler(16));
            let found = self
                .scan_reader(canary.as_slice())
                .map_err(|error| evidence(format!("the secret scan self-check failed: {error}")))?
                .1;
            if found != Some(label.as_str()) {
                return Err(evidence(format!(
                    "the secret scan cannot be demonstrated: its self-check missed a planted {label}"
                )));
            }
        }
        let clean = filler(2 * SCAN_CHUNK + 7);
        let (bytes, found) = self
            .scan_reader(clean.as_slice())
            .map_err(|error| evidence(format!("the secret scan self-check failed: {error}")))?;
        if found.is_some() || bytes != clean.len() as u64 {
            return Err(evidence(
                "the secret scan cannot be demonstrated: its self-check misread a clean canary"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Refuses an entry whose name holds a secret. The diagnostic names only
    /// its directory, never the entry: printing the name would print the
    /// secret.
    fn check_name(&self, root: &Path, path: &Path) -> HarnessResult<()> {
        let Some(label) = path
            .file_name()
            .and_then(|name| self.first_in(name.as_bytes()))
        else {
            return Ok(());
        };
        let parent = path
            .parent()
            .map(|parent| relative(root, parent))
            .unwrap_or_default();
        Err(evidence(format!(
            "the secret scan found the {label} in the name of an entry of {}/; the name is \
             withheld",
            self.redact(&parent).0
        )))
    }

    fn scan_file(&self, root: &Path, path: &Path, report: &mut ScanReport) -> HarnessResult<()> {
        self.check_name(root, path)?;
        let rel = relative(root, path);
        let undemonstrable = |why: String| {
            evidence(format!(
                "the secret scan cannot be demonstrated for {rel}: {why}"
            ))
        };
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| undemonstrable(format!("open: {error}")))?;
        let meta = file
            .metadata()
            .map_err(|error| undemonstrable(format!("stat: {error}")))?;
        if !meta.file_type().is_file() {
            return Err(undemonstrable("not a regular file".into()));
        }
        let (bytes, found) = self
            .scan_reader(file)
            .map_err(|error| undemonstrable(format!("read: {error}")))?;
        if let Some(label) = found {
            return Err(evidence(format!(
                "the secret scan found the {label} in {rel}"
            )));
        }
        report.files += 1;
        report.bytes += bytes;
        report.paths.push(rel);
        Ok(())
    }

    fn empty_report(&self) -> ScanReport {
        ScanReport {
            files: 0,
            directories: 0,
            bytes: 0,
            needles: self.needles.len(),
            paths: Vec::new(),
        }
    }

    /// Scans every entry below `root`, file names included, never following
    /// a symlink. Every entry's name is checked before anything else about
    /// it is reported. Anything that is not a regular file or a directory
    /// fails closed: the scan cannot be demonstrated for it.
    pub fn scan_tree(&self, root: &Path) -> HarnessResult<ScanReport> {
        self.self_check()?;
        let mut report = self.empty_report();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            let rel = relative(root, &dir);
            let meta = fs::symlink_metadata(&dir).map_err(|error| {
                evidence(format!(
                    "the secret scan cannot be demonstrated for {rel}: {error}"
                ))
            })?;
            if !meta.file_type().is_dir() {
                return Err(evidence(format!(
                    "the secret scan cannot be demonstrated for {rel}: not a directory"
                )));
            }
            report.directories += 1;
            let mut entries = Vec::new();
            for entry in fs::read_dir(&dir).map_err(|error| {
                evidence(format!(
                    "the secret scan cannot be demonstrated for {rel}: {error}"
                ))
            })? {
                let entry = entry.map_err(|error| {
                    evidence(format!(
                        "the secret scan cannot be demonstrated for {rel}: {error}"
                    ))
                })?;
                entries.push(entry.path());
            }
            entries.sort();
            for path in entries {
                self.check_name(root, &path)?;
                let rel = relative(root, &path);
                let kind = fs::symlink_metadata(&path)
                    .map_err(|error| {
                        evidence(format!(
                            "the secret scan cannot be demonstrated for {rel}: {error}"
                        ))
                    })?
                    .file_type();
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file() {
                    self.scan_file(root, &path, &mut report)?;
                } else {
                    return Err(evidence(format!(
                        "the secret scan cannot be demonstrated for {rel}: it is a {}, not a \
                         regular file or a directory",
                        describe(kind)
                    )));
                }
            }
        }
        if report.files == 0 {
            return Err(evidence(format!(
                "the secret scan cannot be demonstrated: {} holds no file",
                root.display()
            )));
        }
        report.paths.sort();
        Ok(report)
    }

    /// Scans the named regular files below `root`.
    pub fn scan_paths(&self, root: &Path, paths: &[PathBuf]) -> HarnessResult<ScanReport> {
        self.self_check()?;
        let mut report = self.empty_report();
        for path in paths {
            self.scan_file(root, path, &mut report)?;
        }
        Ok(report)
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn describe(kind: fs::FileType) -> &'static str {
    if kind.is_symlink() {
        "symlink"
    } else if kind.is_fifo() {
        "fifo"
    } else if kind.is_socket() {
        "socket"
    } else if kind.is_block_device() || kind.is_char_device() {
        "device"
    } else {
        "special file"
    }
}

/// `path` relative to `root`, for messages and manifests.
pub fn relative(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".into(),
        Ok(rel) => rel.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// Writes `value` durably: a private temporary file, fsync, rename, then an
/// fsync of the directory.
pub fn write_json(path: &Path, value: &Value, kind: Kind) -> HarnessResult<()> {
    let failed = |what: &str, error: std::io::Error| {
        HarnessError::io(kind, &format!("{what} {}", path.display()), &error)
    };
    let name = path
        .file_name()
        .ok_or_else(|| HarnessError::new(kind, format!("{} names no file", path.display())))?;
    let mut temporary = name.to_os_string();
    temporary.push(".tmp");
    let temporary = path.with_file_name(temporary);
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| {
        HarnessError::new(kind, format!("serialize {}: {error}", path.display()))
    })?;
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(failed("clear the temporary file for", error)),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&temporary)
        .map_err(|error| failed("create the temporary file for", error))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| failed("write", error))?;
    drop(file);
    fs::rename(&temporary, path).map_err(|error| failed("publish", error))?;
    if let Some(parent) = path.parent() {
        File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| failed("sync the directory of", error))?;
    }
    Ok(())
}
