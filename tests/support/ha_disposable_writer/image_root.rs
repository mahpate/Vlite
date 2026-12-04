//! Read-only views of a disposable writer's image root, for the rows. The
//! attempts come from the server's own offline reader (decision 16b, D5),
//! bound to one authority's identity. The tree snapshot keeps every
//! directory and file name, and the exact bytes of every JSON witness. With
//! it a row proves that a refused start allocated nothing and touched no
//! other attempt's witnesses. An attempt's database is read only through a
//! scratch copy taken once its writers have exited (request 9,
//! `Fixture::attempt_copy`), which the library opens read-only. Nothing here
//! follows a link or writes.

use super::capacity::sha256_hex;
use super::fixture::AuthorityFiles;
use super::{HarnessError, HarnessResult, Kind};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use vlite::server::{AttemptView, read_attempt, read_attempts};
use vlite::{Database, LogSegment, Record};

const MAX_ENTRIES: usize = 4096;
const MAX_WITNESS_BYTES: u64 = 1024 * 1024;
/// An attempt's database, in its attempt directory (S2's layout).
const DATABASE_FILE: &str = "database.vlite";

/// One entry under the root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Directory,
    /// A `.json` file and its exact bytes.
    Witness(Vec<u8>),
    /// Any other regular file, by name only.
    File,
}

/// Every entry under a root, by its path relative to the root.
pub type Tree = BTreeMap<PathBuf, Entry>;

/// Snapshots the tree under `root`. A link, a special file, a witness over
/// 1 MiB or more than 4096 entries fails it.
pub fn tree(root: &Path) -> HarnessResult<Tree> {
    let io = |what: &str, error: std::io::Error| HarnessError::io(Kind::Protocol, what, &error);
    let mut tree = Tree::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in fs::read_dir(root.join(&relative)).map_err(|e| io("list the image root", e))? {
            let entry = entry.map_err(|e| io("list the image root", e))?;
            let name = relative.join(entry.file_name());
            let path = root.join(&name);
            let meta = fs::symlink_metadata(&path).map_err(|e| io("inspect the image root", e))?;
            let kind = if meta.is_dir() {
                pending.push(name.clone());
                Entry::Directory
            } else if !meta.is_file() {
                return Err(HarnessError::new(
                    Kind::Protocol,
                    format!(
                        "{} under the image root is a link or a special file",
                        name.display()
                    ),
                ));
            } else if name
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                Entry::Witness(witness(&path, &name)?)
            } else {
                Entry::File
            };
            tree.insert(name, kind);
            if tree.len() > MAX_ENTRIES {
                return Err(HarnessError::new(
                    Kind::Protocol,
                    format!("the image root holds over {MAX_ENTRIES} entries"),
                ));
            }
        }
    }
    Ok(tree)
}

fn witness(path: &Path, name: &Path) -> HarnessResult<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_WITNESS_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| HarnessError::io(Kind::Protocol, "read a witness", &error))?;
    if bytes.len() as u64 > MAX_WITNESS_BYTES {
        return Err(HarnessError::new(
            Kind::Protocol,
            format!("the witness {} exceeds 1 MiB", name.display()),
        ));
    }
    Ok(bytes)
}

/// Every attempt at `epoch` of the authority `files` names, with the
/// seed's `lineage` (an output of the bootstrap, not `files.lineage`), as
/// the server's offline reader reads them, sorted by nonce.
pub fn attempts(
    files: &AuthorityFiles,
    lineage: &str,
    epoch: u64,
) -> HarnessResult<Vec<AttemptView>> {
    read_attempts(
        &files.image_root,
        &files.installation_id,
        &files.scope_id,
        lineage,
        epoch,
    )
    .map_err(|error| {
        HarnessError::new(
            Kind::Protocol,
            format!("the offline attempt reader refused: {error}"),
        )
    })
}

/// Request 9: where `attempt`, of the authority `files` names, keeps its
/// database, in S2's frozen layout:
/// `<root>/<sha256(installation \0 scope \0 lineage)>/e-<E:020>/a-<nonce>/database.vlite`.
/// The attempt must be of these files' installation and scope, with a nonce
/// of 32 lowercase hex digits (`Kind::Fixture` otherwise). The server's
/// offline reader must still read it, and its view now is returned with the
/// path. The database must be a regular file. Nothing is opened or written.
pub fn attempt_database(
    files: &AuthorityFiles,
    attempt: &AttemptView,
) -> HarnessResult<(PathBuf, AttemptView)> {
    if attempt.installation_id != files.installation_id || attempt.scope_id != files.scope_id {
        return Err(HarnessError::new(
            Kind::Fixture,
            format!(
                "attempt {:?} is of {}/{}, not of these files' authority {}/{}",
                attempt.nonce,
                attempt.installation_id,
                attempt.scope_id,
                files.installation_id,
                files.scope_id
            ),
        ));
    }
    let nonce = attempt.nonce.as_str();
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if nonce.len() != 32 || !nonce.bytes().all(hex) {
        return Err(HarnessError::new(
            Kind::Fixture,
            format!("attempt nonce {nonce:?} is not 32 lowercase hex digits"),
        ));
    }
    let now = read_attempt(
        &files.image_root,
        &files.installation_id,
        &files.scope_id,
        &attempt.lineage,
        attempt.epoch,
        nonce,
    )
    .map_err(|error| {
        HarnessError::new(
            Kind::Protocol,
            format!("the offline attempt reader refused attempt {nonce}: {error}"),
        )
    })?;
    let identity = [
        files.installation_id.as_str(),
        files.scope_id.as_str(),
        attempt.lineage.as_str(),
    ]
    .join("\0");
    let path = files
        .image_root
        .join(sha256_hex(identity.as_bytes()))
        .join(format!("e-{:020}", attempt.epoch))
        .join(format!("a-{nonce}"))
        .join(DATABASE_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => Ok((path, now)),
        Ok(_) => Err(HarnessError::new(
            Kind::Protocol,
            format!(
                "attempt {nonce}'s database {} is a link or not a regular file",
                path.display()
            ),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Err(HarnessError::new(
            Kind::Protocol,
            format!("attempt {nonce} has no database at {}", path.display()),
        )),
        Err(error) => Err(HarnessError::io(
            Kind::Protocol,
            "inspect an attempt's database",
            &error,
        )),
    }
}

/// Request 9: a scratch copy of one attempt's database
/// (`Fixture::attempt_copy`), opened read-only with the library, for the
/// copy's records by ID, its sequence and its log. Only the copy is ever
/// opened, never the original, and the library never writes it.
pub struct ScratchDatabase {
    path: PathBuf,
    attempt: AttemptView,
    database: Database,
}

impl fmt::Debug for ScratchDatabase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScratchDatabase")
            .field("path", &self.path)
            .field("attempt", &self.attempt.nonce)
            .finish_non_exhaustive()
    }
}

impl ScratchDatabase {
    /// Opens the copy at `path` with `Database::open_read_only`, which
    /// validates every frame and rejects an incomplete tail rather than
    /// repairing it. A copy it refuses stays where it is.
    pub fn open(path: PathBuf, attempt: AttemptView) -> HarnessResult<Self> {
        let database =
            Database::open_read_only(&path).map_err(|error| library(&path, "open", &error))?;
        Ok(Self {
            path,
            attempt,
            database,
        })
    }

    /// The copy, `copies/<name>` in the fixture's root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The attempt as the offline reader read it when the copy was taken.
    pub fn attempt(&self) -> &AttemptView {
        &self.attempt
    }

    /// The library's read-only handle on the copy.
    pub fn database(&self) -> &Database {
        &self.database
    }

    /// The copy's committed sequence.
    pub fn sequence(&self) -> HarnessResult<u64> {
        self.database
            .read_snapshot()
            .map(|snapshot| snapshot.sequence())
            .map_err(|error| library(&self.path, "read the sequence of", &error))
    }

    /// `id`'s record, if the copy holds one.
    pub fn record(&self, id: u64) -> HarnessResult<Option<Record>> {
        self.database
            .get(id)
            .map(|record| record.cloned())
            .map_err(|error| library(&self.path, "read a record of", &error))
    }

    /// The sequence of `id`'s latest put, if the copy holds one
    /// (`Database::revision`).
    pub fn revision(&self, id: u64) -> HarnessResult<Option<u64>> {
        self.database
            .revision(id)
            .map_err(|error| library(&self.path, "read a revision of", &error))
    }

    /// Every commit after `sequence`, as `Database::export_log` cuts it,
    /// bounded by the copy's own length so that none is left out.
    pub fn log_after(&self, sequence: u64) -> HarnessResult<LogSegment> {
        let length = fs::metadata(&self.path)
            .map_err(|error| HarnessError::io(Kind::Protocol, "inspect a scratch copy", &error))?
            .len();
        self.database
            .export_log(sequence, usize::try_from(length).unwrap_or(usize::MAX))
            .map_err(|error| library(&self.path, "export the log of", &error))
    }
}

fn library(path: &Path, what: &str, error: &vlite::Error) -> HarnessError {
    HarnessError::new(
        Kind::Protocol,
        format!(
            "the library could not {what} the scratch copy {}: {error}",
            path.display()
        ),
    )
}
