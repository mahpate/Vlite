//! Control capability files. Each is created with create_new and mode 0600,
//! holds exactly `{"run","token"}` with a fresh 32-byte token, and is removed
//! at finish (or when its last handle drops). The token never reaches argv,
//! the environment, a log or an artifact: a child only gets the file's path.

use super::{HarnessError, HarnessResult, Kind, fresh_bytes, hex, slug};
use std::fmt;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const CAPABILITY_MODE: u32 = 0o600;
const MAX_RUN: usize = 64;

fn refuse(message: String) -> HarnessError {
    HarnessError::new(Kind::Capability, message)
}

/// A control run ID: 1-64 ASCII letters, digits or hyphens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunId(String);

impl RunId {
    pub fn new(text: &str) -> HarnessResult<Self> {
        let valid = (1..=MAX_RUN).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(refuse(format!(
                "run ID {:?} is not 1-{MAX_RUN} ASCII letters, digits or hyphens",
                text.chars().take(80).collect::<String>()
            )))
        }
    }

    /// `s7-<label>-<8 random hex digits>`.
    pub fn fresh(label: &str) -> HarnessResult<Self> {
        let random = fresh_bytes::<4>(Kind::Capability)?;
        Self::new(&format!("s7-{}-{}", slug(label, 40), hex(&random)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

struct Inner {
    path: PathBuf,
    run: RunId,
    token: [u8; 32],
    removed: AtomicBool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if !self.removed.swap(true, Ordering::SeqCst) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A capability file. Clones share it: the fixture keeps one to remove the
/// file before packaging, and the last handle to drop removes it too.
#[derive(Clone)]
pub struct Capability(Arc<Inner>);

impl fmt::Debug for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Capability")
            .field("path", &self.0.path)
            .field("run", &self.0.run)
            .field("token", &"<redacted>")
            .field("removed", &self.removed())
            .finish()
    }
}

impl Capability {
    /// Creates `<dir>/<run>.capability`, never replacing an existing file.
    pub fn create(dir: &Path, run: RunId) -> HarnessResult<Self> {
        let path = dir.join(format!("{}.capability", run.as_str()));
        let token = fresh_bytes::<32>(Kind::Capability)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(CAPABILITY_MODE)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|error| {
                HarnessError::io(
                    Kind::Capability,
                    &format!("create the capability file {} (create_new)", path.display()),
                    &error,
                )
            })?;
        // The file is ours only from here, so a refused create_new never
        // removes someone else's file.
        let capability = Self(Arc::new(Inner {
            path,
            run,
            token,
            removed: AtomicBool::new(false),
        }));
        let failed = |what: &str, error: std::io::Error| {
            HarnessError::io(
                Kind::Capability,
                &format!("{what} the capability file {}", capability.path().display()),
                &error,
            )
        };
        // The umask can only narrow the creation mode; set it exactly.
        file.set_permissions(Permissions::from_mode(CAPABILITY_MODE))
            .map_err(|error| failed("set the mode of", error))?;
        let body = format!(
            "{{\"run\":\"{}\",\"token\":\"{}\"}}",
            capability.run().as_str(),
            capability.token_hex()
        );
        file.write_all(body.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|error| failed("write", error))?;
        let meta = file.metadata().map_err(|error| failed("stat", error))?;
        // SAFETY: geteuid has no preconditions.
        let euid = unsafe { libc::geteuid() };
        if !meta.file_type().is_file()
            || meta.mode() & 0o7777 != CAPABILITY_MODE
            || meta.nlink() != 1
            || meta.uid() != euid
        {
            return Err(refuse(format!(
                "the capability file {} is not a private regular file (mode {:o}, {} links, \
                 owner {})",
                capability.path().display(),
                meta.mode() & 0o7777,
                meta.nlink(),
                meta.uid()
            )));
        }
        Ok(capability)
    }

    pub fn path(&self) -> &Path {
        &self.0.path
    }

    pub fn run(&self) -> &RunId {
        &self.0.run
    }

    /// The token as the 64 lowercase hex digits the file holds.
    pub fn token_hex(&self) -> String {
        hex(&self.0.token)
    }

    /// Every form the token could leak in, for redaction and the scan.
    pub fn needles(&self) -> Vec<(String, Vec<u8>)> {
        let label = |form: &str| format!("control token of run {} ({form})", self.run().as_str());
        let lower = self.token_hex();
        vec![
            (label("hex"), lower.clone().into_bytes()),
            (label("upper hex"), lower.to_ascii_uppercase().into_bytes()),
            (label("bytes"), self.0.token.to_vec()),
        ]
    }

    pub fn removed(&self) -> bool {
        self.0.removed.load(Ordering::SeqCst)
    }

    /// Removes the file. True when this call removed it.
    pub fn remove(&self) -> HarnessResult<bool> {
        if self.removed() {
            return Ok(false);
        }
        match fs::remove_file(self.path()) {
            Ok(()) => {
                self.0.removed.store(true, Ordering::SeqCst);
                Ok(true)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.0.removed.store(true, Ordering::SeqCst);
                Ok(false)
            }
            Err(error) => Err(HarnessError::io(
                Kind::Capability,
                &format!("remove the capability file {}", self.path().display()),
                &error,
            )),
        }
    }
}
