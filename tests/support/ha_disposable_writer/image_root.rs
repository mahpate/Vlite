//! Read-only views of a disposable writer's image root, for the rows. The
//! attempts come from the server's own offline reader (decision 16b, D5),
//! bound to one authority's identity. The tree snapshot keeps every
//! directory and file name, and the exact bytes of every JSON witness. With
//! it a row proves that a refused start allocated nothing and touched no
//! other attempt's witnesses. Nothing here follows a link or writes.

use super::fixture::AuthorityFiles;
use super::{HarnessError, HarnessResult, Kind};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use vlite::server::{AttemptView, read_attempts};

const MAX_ENTRIES: usize = 4096;
const MAX_WITNESS_BYTES: u64 = 1024 * 1024;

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
