//! A candidate Linux seed placement for file systems without `O_TMPFILE`
//! (the owned ACA Azure Files NFS mount answers `EOPNOTSUPP`): the seed is
//! created exclusively at its final name *sealed* (mode 0000), written and
//! synced through the creating handle, and only then unsealed to 0600.
//!
//! Nothing is ever renamed, linked or removed by path, so no staging name
//! needs cleanup. While sealed, a process without `CAP_DAC_OVERRIDE` (the
//! writer runs as UID 10001) cannot open the name, so a partial is never
//! readable as a database. A crash leaves the sealed file at the target:
//! it is preserved and refused on every retry (`seed_install_conflict`),
//! the same rule as the Windows install file.
//!
//! **Unwired.** [`super::place`] and `install_create_from` are unchanged.
//! Adopting this needs authorized NFS evidence that the creating handle
//! can write a mode-0000 file, that other opens are denied, and that
//! `fchmod`, `fsync` and identity read-back behave as on local file systems
//! (see `deploy/azure-container-apps/ha/verify-seed-sealed-place.py`), plus
//! OD-002: an authorized installer that reaches the writer's share before
//! the writer starts. A privileged (root) observer can still open a sealed
//! file.
use super::*;

/// [`place_sealed_with`] with no hook.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn place_sealed(dir: &Path, target: &Path, bytes: &[u8]) -> Result<Placement, ApiError> {
    place_sealed_with(dir, target, bytes, &mut |_| {})
}

/// Places exactly `bytes` at `target`, create-only, as described in the
/// module docs. `before_unseal` runs (tests only) after the sealed write
/// and sync, before `fchmod`. Replays:
/// - a sealed entry (a regular file with no permission bits), complete or
///   not: [`install_conflict`], preserved;
/// - an exact private single-link file: [`Placement::Matched`];
/// - anything else, including a link: [`install_conflict`], never followed
///   or replaced.
///
/// After unsealing, the target must read back as the very file created
/// (identity, one link, private, exact bytes), else it is refused and both
/// files are kept.
#[cfg_attr(not(test), allow(dead_code))]
fn place_sealed_with(
    dir: &Path,
    target: &Path,
    bytes: &[u8],
    before_unseal: &mut dyn FnMut(&Path),
) -> Result<Placement, ApiError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    match std::fs::symlink_metadata(target) {
        Ok(meta) if meta.file_type().is_file() && meta.mode() & 0o7777 == 0 => {
            return Err(install_conflict());
        }
        _ => {}
    }
    match inspect_install(target, bytes, None)? {
        Found::Exact => return sync_install_directory(dir).map(|()| Placement::Matched),
        Found::Refused => return Err(install_conflict()),
        Found::Absent => {}
    }
    // `create_new` is `O_CREAT|O_EXCL`: an existing name, including a
    // dangling link, fails and is never followed.
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o000)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(target)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(install_conflict());
        }
        Err(_) => return Err(install_failed()),
    };
    let created = facts(&file).map_err(|_| install_failed())?;
    let sealed = file.metadata().map_err(|_| install_failed())?.mode() & 0o7777 == 0;
    if !sealed || created.links != 1 || created.private != Some(true) {
        return Err(install_failed());
    }
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| install_failed())?;
    before_unseal(target);
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .and_then(|()| file.sync_all())
        .map_err(|_| install_failed())?;
    drop(file);
    sync_install_directory(dir)?;
    match inspect_install(target, bytes, Some(created.id))? {
        Found::Exact => Ok(Placement::Created),
        Found::Refused => Err(install_conflict()),
        Found::Absent => Err(install_failed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    const SEED: &[u8] = b"exactly the verified seed bytes";

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn root() -> bool {
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }

    #[test]
    fn a_sealed_seed_is_unreadable_until_complete_then_replays() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vectors.vlite");
        let mut seen = None;
        let placed = place_sealed_with(dir.path(), &target, SEED, &mut |path| {
            // Complete and synced, still sealed: unopenable without
            // `CAP_DAC_OVERRIDE`.
            seen = Some((
                mode(path),
                std::fs::File::open(path).err().map(|e| e.kind()),
            ));
        })
        .unwrap();
        assert_eq!(placed, Placement::Created);
        let (sealed, open) = seen.unwrap();
        assert_eq!(sealed, 0);
        if !root() {
            assert_eq!(open, Some(std::io::ErrorKind::PermissionDenied));
        }
        assert_eq!(mode(&target), 0o600);
        assert_eq!(std::fs::read(&target).unwrap(), SEED);
        assert_eq!(std::fs::metadata(&target).unwrap().nlink(), 1);
        assert!(super::super::holds_as_created(&target, SEED));
        // A replay matches and writes nothing.
        let before = std::fs::metadata(&target).unwrap().ino();
        assert_eq!(
            place_sealed(dir.path(), &target, SEED).unwrap(),
            Placement::Matched
        );
        assert_eq!(std::fs::metadata(&target).unwrap().ino(), before);
    }

    #[test]
    fn a_crash_while_sealed_is_preserved_and_refused_on_every_retry() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vectors.vlite");
        // Torn and complete sealed leftovers are both refused.
        for left in [&SEED[..7], SEED] {
            std::fs::write(&target, left).unwrap();
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
            for _ in 0..2 {
                assert_eq!(
                    place_sealed(dir.path(), &target, SEED).unwrap_err().code,
                    "seed_install_conflict"
                );
            }
            assert_eq!(mode(&target), 0);
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), left);
            std::fs::remove_file(&target).unwrap();
        }
    }

    #[test]
    fn an_occupied_linked_or_replaced_target_is_never_followed_or_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vectors.vlite");
        let refused = |target: &Path| place_sealed(dir.path(), target, SEED).unwrap_err().code;
        // A foreign, a non-private exact and a linked file are kept.
        std::fs::write(&target, b"another database").unwrap();
        assert_eq!(refused(&target), "seed_install_conflict");
        assert_eq!(std::fs::read(&target).unwrap(), b"another database");
        std::fs::write(&target, SEED).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(refused(&target), "seed_install_conflict");
        assert_eq!(mode(&target), 0o644);
        std::fs::remove_file(&target).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::os::unix::fs::symlink(&elsewhere, &target).unwrap();
        assert_eq!(refused(&target), "seed_install_conflict");
        assert!(!elsewhere.exists());
        std::fs::remove_file(&target).unwrap();

        // Replaced while sealed: the substitute and the moved original are
        // both kept, and nothing is success.
        let moved = dir.path().join("moved");
        let err = place_sealed_with(dir.path(), &target, SEED, &mut |path| {
            std::fs::rename(path, &moved).unwrap();
            std::fs::write(path, SEED).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        })
        .unwrap_err();
        assert_eq!(err.code, "seed_install_conflict");
        assert_eq!(std::fs::read(&target).unwrap(), SEED);
        assert_eq!(mode(&moved), 0o600);
        std::fs::set_permissions(&moved, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(std::fs::read(&moved).unwrap(), SEED);
    }
}
