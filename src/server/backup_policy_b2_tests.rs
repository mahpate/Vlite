//! DD-009 S6 slice B2 (`dd009-s3-admission.md`, "B2 ↔ C port"): a
//! disposable writer's archive work belongs to its startup attempt
//! (decision 24(d), (e) and (j)).
//! - Each snapshot's spool is cut, then reserved through slice C's port
//!   before it exists, and retained, charged, until a later confirmed
//!   snapshot of the same attempt supersedes it (decision 31(c); see
//!   `reclaim_tests`).
//! - Each HA baseline or checkpoint registers its uploads before its first
//!   write and settles them after it ends.
//! - A permitted restore checks its space strictly.
//! - Nothing at the real entrypoints deletes, renames or truncates
//!   anything, except the runtime's atomic replacement of `state.json` and
//!   the reclamation of a superseded spool that the port journaled first.
//!
//! The port is the test fake, `cloud_backup::work::fake`.
use super::s3_tests::{
    INSTALLATION_ID, disposable_policy, head, setup_disposable_as, unconfirmed_set_record,
    unresolved_head_cas, write,
};
use super::tests::Env;
use super::*;
use crate::server::authority::{AuthorityStore, HeadRef};
use crate::server::cloud_backup::archive::RestorePlan;
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use crate::server::cloud_backup::work::fake::{Events, Fake, Unbound};
use crate::server::cloud_backup::work::{
    HeadOutcome, ROLE_MANIFEST, RestorePermit, Spool, SpoolOutcome, UploadKind, allocated_under,
};
use crate::server::cloud_backup::{Blob, Cond, FREE_BYTES, ObjectStore, StoreError};
use crate::server::image_quarantine::{Peak, Reservation, Unknown};
use crate::server::writer_fence::admission::Budget;
use crate::server::writer_fence::attempt::AttemptNonce;
use crate::server::writer_fence::first_head::first_head_name;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

const BUDGET: Budget = Budget {
    commits: 1 << 20,
    bytes: 1 << 40,
};
pub(super) const PREFIX: &str = "vlite/prod/";

// ------------------------------------------------------------- fixtures

/// Logs every store write into the test's events, as `"{store} put
/// {create|match} {name}"` or `"{store} delete {name}"`, then forwards it.
struct Spy {
    inner: Arc<Memory>,
    store: &'static str,
    events: Events,
}

impl Spy {
    fn wrote(&self, name: &str, cond: &Cond<'_>) {
        let cond = match cond {
            Cond::Create => "create",
            Cond::Match(_) => "match",
        };
        self.events
            .push(format!("{} put {cond} {name}", self.store));
    }
}

impl ObjectStore for Spy {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.inner.get(name, max)
    }

    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        self.inner.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.wrote(name, &cond);
        self.inner.put(name, bytes, cond)
    }

    fn put_file(&self, name: &str, path: &FilePath, cond: Cond<'_>) -> Result<String, StoreError> {
        self.wrote(name, &cond);
        self.inner.put_file(name, path, cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.events.push(format!("{} delete {name}", self.store));
        self.inner.delete(name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.inner.list(prefix)
    }
}

/// `env`'s stores, each write logged into `events`.
fn spied_sets(env: &Env, events: &Events) -> Sets {
    let spy = |inner: &Arc<Memory>, store| -> Arc<dyn ObjectStore> {
        Arc::new(Spy {
            inner: inner.clone(),
            store,
            events: events.clone(),
        })
    };
    Sets::new(
        spy(&env.meta, "meta"),
        spy(&env.data, "data"),
        false,
        PREFIX.into(),
    )
}

fn spied(env: &Env, events: &Events) -> Connector {
    let (meta, data, events) = (env.meta.clone(), env.data.clone(), events.clone());
    Box::new(move |target: &Target| {
        let spy = |inner: &Arc<Memory>, store| -> Arc<dyn ObjectStore> {
            Arc::new(Spy {
                inner: inner.clone(),
                store,
                events: events.clone(),
            })
        };
        Ok(Sets::new(
            spy(&meta, "meta"),
            spy(&data, "data"),
            false,
            target.prefix.clone(),
        ))
    })
}

/// Which port the attempt's runtime has.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Port {
    /// None: the interim until slice C.
    None,
    /// The fake, for this attempt.
    Own,
    /// The fake, for another attempt of the same writer.
    Other,
}

/// A disposable writer whose archive runtime is its attempt's own
/// (`Runtime::open_attempt_with`, as S2d builds it), on spied stores.
pub(super) struct Attempt {
    pub(super) env: Env,
    pub(super) store: AuthorityStore,
    pub(super) h: Handle,
    pub(super) root: tempfile::TempDir,
    pub(super) runtime: Arc<Runtime>,
    pub(super) events: Events,
    pub(super) port: Option<Arc<Fake>>,
}

pub(super) fn attempt(nonce: u8, port: Port) -> Attempt {
    let (env, store) = setup_disposable_as(BUDGET, nonce);
    let h = Handle::new(&env.service);
    let identity = h
        .writer_fence
        .attempt()
        .expect("a disposable writer has its attempt");
    let events = Events::default();
    let root = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::open_attempt_with(
        root.path().join("backup-state"),
        &identity,
        spied(&env, &events),
    )
    .unwrap();
    let port = match port {
        Port::None => None,
        Port::Own => Some(Arc::new(Fake::new(identity, events.clone()))),
        Port::Other => {
            let mut other = identity;
            other.attempt = AttemptNonce::new([nonce.wrapping_add(1); 16]);
            Some(Arc::new(Fake::new(other, events.clone())))
        }
    };
    if let Some(port) = &port {
        runtime = runtime.with_attempt_work(port.clone());
    }
    runtime.seed_installation(INSTALLATION_ID).unwrap();
    runtime
        .configure(disposable_policy(BUDGET.commits, BUDGET.bytes), &h, now())
        .unwrap();
    events.take();
    Attempt {
        env,
        store,
        h,
        root,
        runtime: Arc::new(runtime),
        events,
        port,
    }
}

impl Attempt {
    pub(super) fn backup_state(&self) -> PathBuf {
        self.root.path().join("backup-state")
    }

    pub(super) fn staging(&self) -> PathBuf {
        self.backup_state().join("staging")
    }

    pub(super) fn port(&self) -> &Fake {
        self.port.as_deref().expect("a ported attempt")
    }

    /// The spools in staging, by name, with their bytes.
    pub(super) fn spools(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(self.staging())
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("snapshot-"))
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read(entry.path()).unwrap(),
                )
            })
            .collect()
    }
}

/// `count` records of 2 KiB each, straight to the engine through its meter.
fn grow(env: &Env, first: u64, count: u64) {
    let mut owner = env.service.database.write().unwrap();
    let db = owner.as_mut().unwrap();
    for id in first..first + count {
        db.put(id, &[id as f32, 0.5, 2.0], &[0x5a; 2048]).unwrap();
    }
}

/// The data-store key of `set_id`'s baseline object with `role`.
fn baseline_object(env: &Env, set_id: &str, role: &str) -> String {
    let manifest: Value = serde_json::from_slice(
        &env.data
            .raw(&format!("{PREFIX}sets/{set_id}/manifest.json"))
            .unwrap(),
    )
    .unwrap();
    let sha256 = manifest["manifest"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|object| object["role"] == role)
        .unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    format!("{PREFIX}sets/{set_id}/objects/{sha256}")
}

/// The position of the first event that starts with `prefix`.
#[track_caller]
pub(super) fn at(events: &[String], prefix: &str) -> usize {
    events
        .iter()
        .position(|event| event.starts_with(prefix))
        .unwrap_or_else(|| panic!("no `{prefix}` event in {events:#?}"))
}

pub(super) fn count(events: &[String], prefix: &str) -> usize {
    events
        .iter()
        .filter(|event| event.starts_with(prefix))
        .count()
}

/// The names of the data-store objects the events created.
fn created_data(events: &[String]) -> BTreeSet<String> {
    events
        .iter()
        .filter_map(|event| event.strip_prefix("data put create "))
        .map(str::to_owned)
        .collect()
}

/// The store writes of backup sets (anything but the prefix owner marker).
fn set_writes(events: &[String]) -> Vec<&String> {
    events
        .iter()
        .filter(|event| event.contains(" put ") && event.contains("/sets/"))
        .collect()
}

// ------------------------------------------------------------ IO spies

/// One file's length, SHA-256 and identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seen {
    len: u64,
    sha256: String,
    id: (u64, u64),
}

/// The file's identity: the Unix device and inode.
#[cfg(unix)]
fn identity(path: &FilePath) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

/// The file's identity: the Windows volume serial and file index.
#[cfg(windows)]
fn identity(path: &FilePath) -> (u64, u64) {
    use std::os::windows::io::AsRawHandle;
    /// `BY_HANDLE_FILE_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct Information {
        attributes: u32,
        times: [u32; 6],
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: std::os::windows::io::RawHandle,
            information: *mut Information,
        ) -> i32;
    }
    let file = std::fs::File::open(path).unwrap();
    let mut information = Information::default();
    // SAFETY: `file` keeps the handle open for the call, and `information`
    // is a writable `BY_HANDLE_FILE_INFORMATION`.
    let found = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) };
    assert_ne!(found, 0, "{}", std::io::Error::last_os_error());
    let index = (u64::from(information.index_high) << 32) | u64::from(information.index_low);
    (u64::from(information.volume_serial), index)
}

#[cfg(not(any(unix, windows)))]
fn identity(_: &FilePath) -> (u64, u64) {
    (0, 0)
}

/// Every file under `root`, by its path relative to `root`.
pub(super) fn tree(root: &FilePath) -> BTreeMap<PathBuf, Seen> {
    let mut seen = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            seen.insert(
                path.strip_prefix(root).unwrap().to_path_buf(),
                Seen {
                    len: meta.len(),
                    sha256: format!("{:x}", Sha256::digest(&bytes)),
                    id: identity(&path),
                },
            );
        }
    }
    seen
}

/// Zero-delete across one step (port section, item 5): every file seen
/// before is still there with its identity and bytes, except `state.json`,
/// which the runtime replaces atomically.
#[track_caller]
fn retained(before: &BTreeMap<PathBuf, Seen>, after: &BTreeMap<PathBuf, Seen>, what: &str) {
    retained_except(before, after, what, &BTreeSet::new());
}

/// Decision 31(c): as [`retained`], except that the files in `reclaimable`
/// (paths relative to the root, each journaled by the port before the
/// step's unlink) may be gone. Nothing else may be.
#[track_caller]
pub(super) fn retained_except(
    before: &BTreeMap<PathBuf, Seen>,
    after: &BTreeMap<PathBuf, Seen>,
    what: &str,
    reclaimable: &BTreeSet<PathBuf>,
) {
    for (path, seen) in before {
        if path == FilePath::new("state.json") {
            assert!(after.contains_key(path), "{what}: state.json is gone");
            continue;
        }
        if reclaimable.contains(path) && !after.contains_key(path) {
            continue;
        }
        assert_eq!(
            after.get(path),
            Some(seen),
            "{what}: {} was removed, replaced or changed",
            path.display()
        );
    }
}

/// The event spy, where the kernel reports file events.
#[cfg(target_os = "linux")]
pub(super) mod inotify {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    /// One kernel file event in a watched directory.
    #[derive(Clone, Debug)]
    pub(in crate::server::backup_policy) struct Event {
        pub dir: PathBuf,
        pub name: String,
        pub mask: u32,
        pub cookie: u32,
    }

    /// Watches directories for every creation, change, rename and removal.
    pub(in crate::server::backup_policy) struct Watch {
        fd: i32,
        dirs: BTreeMap<i32, PathBuf>,
    }

    impl Watch {
        pub(in crate::server::backup_policy) fn new(dirs: &[&Path]) -> Self {
            // SAFETY: no arguments but flags; the descriptor is owned here.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            assert!(
                fd >= 0,
                "inotify_init1: {}",
                std::io::Error::last_os_error()
            );
            let mut watch = Self {
                fd,
                dirs: BTreeMap::new(),
            };
            let mask = libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF
                | libc::IN_MOVED_FROM
                | libc::IN_MOVED_TO
                | libc::IN_MODIFY;
            for dir in dirs {
                let path = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()).unwrap();
                // SAFETY: `path` is a NUL-terminated string that outlives the call.
                let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
                assert!(
                    wd >= 0,
                    "inotify_add_watch {}: {}",
                    dir.display(),
                    std::io::Error::last_os_error()
                );
                watch.dirs.insert(wd, dir.to_path_buf());
            }
            watch
        }

        /// Every event since the watch began or was last drained.
        pub(in crate::server::backup_policy) fn drain(&mut self) -> Vec<Event> {
            let mut events = Vec::new();
            let mut buffer = vec![0u8; 1 << 16];
            loop {
                // SAFETY: `buffer` is writable for its whole length.
                let read = unsafe { libc::read(self.fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                if read < 0 {
                    let error = std::io::Error::last_os_error();
                    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock, "{error}");
                    break;
                }
                let read = read as usize;
                let mut at = 0;
                while at < read {
                    let field = |offset: usize| {
                        u32::from_ne_bytes(buffer[at + offset..at + offset + 4].try_into().unwrap())
                    };
                    let (wd, mask, cookie, len) =
                        (field(0) as i32, field(4), field(8), field(12) as usize);
                    let name = &buffer[at + 16..at + 16 + len];
                    let name = name.split(|byte| *byte == 0).next().unwrap_or_default();
                    assert_eq!(
                        mask & libc::IN_Q_OVERFLOW,
                        0,
                        "the inotify queue overflowed"
                    );
                    events.push(Event {
                        dir: self.dirs.get(&wd).cloned().unwrap_or_default(),
                        name: String::from_utf8_lossy(name).into_owned(),
                        mask,
                        cookie,
                    });
                    at += 16 + len;
                }
            }
            events
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: the descriptor is owned here and closed once.
            unsafe { libc::close(self.fd) };
        }
    }

    /// The coordinator's zero-delete rule over one step's events: no
    /// unlink, no rename except a temp the step created onto `state.json`
    /// in `state_dir`, and no change to a file that existed before the
    /// step. Returns the files the step created and kept.
    #[track_caller]
    pub(super) fn check(
        events: &[Event],
        state_dir: &Path,
        what: &str,
    ) -> BTreeSet<(PathBuf, String)> {
        check_except(events, state_dir, what, &BTreeSet::new())
    }

    /// Decision 31(c): as [`check`], except that the step may unlink each
    /// file in `reclaimable` (directory and name, each journaled by the
    /// port before the step's unlink), and nothing else.
    #[track_caller]
    pub(in crate::server::backup_policy) fn check_except(
        events: &[Event],
        state_dir: &Path,
        what: &str,
        reclaimable: &BTreeSet<(PathBuf, String)>,
    ) -> BTreeSet<(PathBuf, String)> {
        let mut created = BTreeSet::new();
        let mut moving = BTreeMap::new();
        for event in events {
            let key = (event.dir.clone(), event.name.clone());
            assert_eq!(
                event.mask & (libc::IN_DELETE_SELF | libc::IN_MOVE_SELF),
                0,
                "{what}: {event:?} removes or moves a watched directory"
            );
            if event.mask & libc::IN_DELETE != 0 {
                assert!(
                    reclaimable.contains(&key),
                    "{what}: {event:?} removes a file that was not journaled for reclamation"
                );
            }
            if event.mask & libc::IN_CREATE != 0 {
                created.insert(key.clone());
            }
            if event.mask & libc::IN_MODIFY != 0 {
                assert!(
                    created.contains(&key),
                    "{what}: {event:?} changes a file the step did not create"
                );
            }
            if event.mask & libc::IN_MOVED_FROM != 0 {
                assert!(
                    created.remove(&key)
                        && event.dir == state_dir
                        && event.name.starts_with(".state.json.")
                        && event.name.ends_with(".tmp"),
                    "{what}: {event:?} renames a file other than a new state temp"
                );
                moving.insert(event.cookie, key);
            }
            if event.mask & libc::IN_MOVED_TO != 0 {
                assert!(
                    moving.remove(&event.cookie).is_some()
                        && event.dir == state_dir
                        && event.name == "state.json",
                    "{what}: {event:?} renames onto something other than state.json"
                );
            }
        }
        assert!(
            moving.is_empty(),
            "{what}: a rename left the watched directories: {moving:?}"
        );
        created
    }
}

// --------------------------------------------- the snapshot spool (item 1)

/// Port section, items 1 and 2. A snapshot's spool is reserved before it
/// exists, under the attempt's own `staging`, then created, copied and
/// settled as materialized, before the baseline registers its uploads.
/// The spool stays: the database's exact bytes, as uploaded. A second
/// snapshot takes a new spool. Once that set is confirmed, the first spool
/// is journaled, then reclaimed (decision 31(c)), and nothing else changes.
#[test]
fn b2_snapshot_spool_is_reserved_before_it_exists_and_retained() {
    let a = attempt(0x51, Port::Own);
    let staging = a.staging();
    a.port().script.lock().unwrap().on_reserve = Some(Box::new(move |spool: &Spool| {
        assert_eq!(spool.path, staging.join(&spool.name));
        assert!(
            !spool.path.exists(),
            "the spool exists before its reservation"
        );
    }));
    a.runtime.run_now(&a.h).unwrap();
    let events = a.events.take();
    let base = head(&a.store).unwrap();

    let spools = a.port().spools.lock().unwrap().clone();
    let [(spool, reservation, settled)] = spools.as_slice() else {
        panic!("one spool expected: {spools:?}");
    };
    let name = &spool.name;
    assert!(
        name.len() == "snapshot-.vlite".len() + 32
            && name.starts_with("snapshot-")
            && name.ends_with(".vlite"),
        "{name}"
    );
    let database = baseline_object(&a.env, &base.set_id, cloud::ROLE_DATABASE);
    let uploaded = a.env.data.raw(&database).unwrap();
    assert_eq!(spool.source_bytes, uploaded.len() as u64);
    assert!(reservation.peak.additional_bytes >= spool.source_bytes);
    assert_eq!(
        settled,
        &Some(SpoolOutcome::Materialized {
            bytes: spool.source_bytes
        })
    );
    assert_eq!(
        a.spools(),
        BTreeMap::from([(name.clone(), uploaded)]),
        "the spool is retained, as uploaded"
    );

    // The spool's reservation and settlement, then the registration, then
    // every write of the set.
    let reserve = at(&events, "reserve_spool ");
    let settle = at(&events, "settle_spool ");
    let register = at(&events, "register_uploads ");
    let set_dir = format!("sets/{}/", base.set_id);
    let first_write = events
        .iter()
        .position(|event| event.contains(" put ") && event.contains(&set_dir))
        .unwrap();
    assert!(
        reserve < settle && settle < register && register < first_write,
        "{events:#?}"
    );
    assert_eq!(count(&events, "reserve_spool "), 1);
    assert_eq!(
        events[settle],
        format!("settle_spool {name} materialized {}", spool.source_bytes)
    );

    // A second snapshot: a new spool. The first one, superseded by a
    // confirmed set, is journaled, then reclaimed; nothing else changes.
    write(&a.env, 100).unwrap();
    let before = tree(&a.backup_state());
    a.runtime.run_now(&a.h).unwrap();
    let first = PathBuf::from(STAGING).join(name);
    retained_except(
        &before,
        &tree(&a.backup_state()),
        "second snapshot",
        &BTreeSet::from([first]),
    );
    let spools = a.spools();
    assert_eq!(spools.len(), 1, "{:?}", spools.keys());
    assert!(!spools.contains_key(name), "{:?}", spools.keys());
    assert_eq!(a.port().spools.lock().unwrap().len(), 2);
    let reclaims = a.port().reclaims.lock().unwrap().clone();
    let [(reclaimed, present)] = reclaims.as_slice() else {
        panic!("one reclamation expected: {reclaims:?}");
    };
    assert_eq!(&reclaimed.spool, name);
    assert!(present, "the spool is journaled before its unlink");
}

/// Port section, items 1 and 4: a refused or unbound reservation creates
/// nothing. There is no spool, settlement, registration or store write,
/// and the archived position stays known (the cut changed nothing).
/// `Capacity` is 507 `writer_image_space_insufficient`; anything else is
/// 503 `writer_attempt_work_unavailable`.
#[test]
fn b2_a_refused_or_unbound_spool_reservation_creates_nothing() {
    let a = attempt(0x52, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    a.events.take();
    let space = (
        StatusCode::INSUFFICIENT_STORAGE,
        "writer_image_space_insufficient",
    );
    let work = (
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_attempt_work_unavailable",
    );
    let cases = [
        (Some(Unknown::Capacity), None, space),
        (Some(Unknown::Changed), None, work),
        (Some(Unknown::Persistence), None, work),
        (Some(Unknown::Missing("ledger")), None, work),
        (Some(Unknown::Unreadable("ledger")), None, work),
        (Some(Unknown::Invalid("ledger")), None, work),
        (None, Some(Unbound::EmptyId), work),
        (None, Some(Unbound::ZeroRevision), work),
        (None, Some(Unbound::ShortBytes), work),
        (None, Some(Unbound::NoInode), work),
    ];
    for (refused, unbound, expected) in cases {
        let why = format!("{refused:?} {unbound:?}");
        {
            let mut script = a.port().script.lock().unwrap();
            script.reserve = refused;
            script.unbound = unbound;
        }
        let spools = a.spools();
        let before = tree(&a.backup_state());
        let error = a.runtime.run_now(&a.h).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            expected,
            "{why}: {}",
            error.message
        );
        let events = a.events.take();
        assert_eq!(count(&events, "reserve_spool "), 1, "{why}: {events:#?}");
        assert!(
            events
                .iter()
                .all(|event| !event.starts_with("settle_spool ")
                    && !event.starts_with("register_uploads ")
                    && !event.contains(" put ")),
            "{why}: {events:#?}"
        );
        assert_eq!(a.spools(), spools, "{why}: no spool");
        retained(&before, &tree(&a.backup_state()), &why);
        if let Err(error) = a.env.service.writer_fence.admit_mutation() {
            panic!("{why}: the position changed: {}", error.code);
        }
    }
}

/// Port section, item 1, B2's ordering: the cut precedes the reservation,
/// so a refused cut reserves nothing. A first-head conflict makes every
/// later cut refuse.
#[test]
fn b2_a_refused_cut_reserves_nothing() {
    let a = attempt(0x53, Port::Own);
    let epoch = a.h.writer_fence.attempt().unwrap().epoch;
    a.env
        .meta
        .set_raw(&first_head_name(PREFIX, epoch), b"{\"conflicting\":true}");
    a.runtime.run_now(&a.h).unwrap_err();
    a.events.take();
    let spools = a.spools();
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(error.code, "writer_archive_position_unknown");
    let events = a.events.take();
    assert_eq!(count(&events, "reserve_spool "), 0, "{events:#?}");
    assert_eq!(a.spools(), spools);
}

/// Port section, item 1: the spool is retained, and stays charged, when
/// the run fails after it exists.
/// - A refused upload: the spool is complete and settled as materialized,
///   and the uploads settle as not advanced.
/// - A copy that fills the volume: 507 `writer_image_space_insufficient`,
///   settled as unsettled, and the partial spool stays.
#[test]
fn b2_spool_is_retained_when_the_run_fails() {
    let a = attempt(0x54, Port::Own);
    a.env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
    a.runtime.run_now(&a.h).unwrap_err();
    let events = a.events.take();
    let spools = a.port().spools.lock().unwrap().clone();
    let [(spool, _, settled)] = spools.as_slice() else {
        panic!("one spool expected: {spools:?}");
    };
    assert_eq!(
        settled,
        &Some(SpoolOutcome::Materialized {
            bytes: spool.source_bytes
        })
    );
    let kept = a.spools();
    assert_eq!(
        kept.get(&spool.name).map(Vec::len),
        Some(spool.source_bytes as usize),
        "the spool is retained"
    );
    let settle = at(&events, "settle_uploads ");
    assert!(
        events[settle].ends_with(" confirmed=0 head=not_advanced"),
        "{events:#?}"
    );

    ops::SPOOL_FAULT.with(|fault| fault.set(Some(std::io::ErrorKind::StorageFull)));
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (
            StatusCode::INSUFFICIENT_STORAGE,
            "writer_image_space_insufficient"
        ),
        "{}",
        error.message
    );
    let events = a.events.take();
    let spools = a.port().spools.lock().unwrap().clone();
    let (spool, _, settled) = spools.last().unwrap();
    assert!(
        matches!(settled, Some(SpoolOutcome::Unsettled { .. })),
        "{settled:?}"
    );
    assert_eq!(count(&events, "register_uploads "), 0, "{events:#?}");
    assert!(
        !events.iter().any(|event| event.contains(" put ")),
        "{events:#?}"
    );
    let now_kept = a.spools();
    assert!(
        now_kept.contains_key(&spool.name),
        "the partial spool stays"
    );
    assert_eq!(now_kept.len(), 2);
    assert_eq!(now_kept.get(&spools[0].0.name), kept.get(&spools[0].0.name));
}

/// Port section, item 1: an unwind deletes nothing and settles nothing.
/// - A panic in the spool's settlement leaves the complete spool and its
///   reservation unsettled.
/// - A panic in the store during the upload leaves the spool and leaves
///   the registration unsettled, which is possibly-late debt.
#[test]
fn b2_spool_is_retained_when_the_run_unwinds() {
    let a = attempt(0x55, Port::Own);
    a.port().script.lock().unwrap().panic_in = Some("settle_spool");
    let unwound = catch_unwind(AssertUnwindSafe(|| a.runtime.run_now(&a.h)));
    assert!(unwound.is_err(), "the settlement did not unwind");
    let spools = a.port().spools.lock().unwrap().clone();
    let [(spool, _, settled)] = spools.as_slice() else {
        panic!("one spool expected: {spools:?}");
    };
    assert_eq!(settled, &None, "an unwind settles nothing");
    assert_eq!(
        a.spools().get(&spool.name).map(Vec::len),
        Some(spool.source_bytes as usize),
        "the spool is retained"
    );
    assert_eq!(count(&a.events.take(), "register_uploads "), 0);

    a.env
        .data
        .hook(Op::Put, "/objects/", || panic!("injected store panic"));
    let unwound = catch_unwind(AssertUnwindSafe(|| a.runtime.run_now(&a.h)));
    assert!(unwound.is_err(), "the upload did not unwind");
    let events = a.events.take();
    assert_eq!(count(&events, "register_uploads "), 1, "{events:#?}");
    assert_eq!(count(&events, "settle_uploads "), 0, "{events:#?}");
    let spools = a.port().spools.lock().unwrap().clone();
    assert_eq!(spools.len(), 2);
    let kept = a.spools();
    for (spool, ..) in &spools {
        assert_eq!(
            kept.get(&spool.name).map(Vec::len),
            Some(spool.source_bytes as usize),
            "{} is retained",
            spool.name
        );
    }
}

/// Port section, item 1: a spool name that already exists refuses through
/// `create_new`, and nothing is overwritten. The reservation settles as
/// unsettled, and nothing is registered or uploaded.
#[test]
fn b2_an_existing_spool_name_refuses_and_is_not_overwritten() {
    const PREDECESSOR: &[u8] = b"a retained predecessor's bytes";
    let a = attempt(0x56, Port::Own);
    a.port().script.lock().unwrap().on_reserve = Some(Box::new(|spool: &Spool| {
        std::fs::write(&spool.path, PREDECESSOR).unwrap();
    }));
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(error.code, "internal_error", "{}", error.message);
    let events = a.events.take();
    let spools = a.port().spools.lock().unwrap().clone();
    let [(spool, _, settled)] = spools.as_slice() else {
        panic!("one spool expected: {spools:?}");
    };
    assert!(
        matches!(settled, Some(SpoolOutcome::Unsettled { .. })),
        "{settled:?}"
    );
    assert_eq!(
        a.spools(),
        BTreeMap::from([(spool.name.clone(), PREDECESSOR.to_vec())])
    );
    assert_eq!(count(&events, "register_uploads "), 0, "{events:#?}");
    assert!(set_writes(&events).is_empty(), "{events:#?}");
}

/// Port section, item 4: a port that accounts for another attempt refuses
/// 503 `writer_attempt_work_unavailable` before any effect.
#[test]
fn b2_a_port_of_another_attempt_refuses_before_any_effect() {
    let a = attempt(0x57, Port::Other);
    let before = tree(&a.backup_state());
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_attempt_work_unavailable"
        ),
        "{}",
        error.message
    );
    let events = a.events.take();
    assert!(events.is_empty(), "{events:#?}");
    assert!(a.spools().is_empty());
    retained(&before, &tree(&a.backup_state()), "another attempt's port");
}

/// Port section, item 4: after an effect, a failed settlement changes
/// nothing. The run publishes, and the latch opens.
#[test]
fn b2_a_failed_settlement_changes_no_outcome() {
    let a = attempt(0x58, Port::Own);
    {
        let mut script = a.port().script.lock().unwrap();
        script.settle_spool = Some(Unknown::Persistence);
        script.settle_uploads = Some(Unknown::Persistence);
    }
    a.runtime.run_now(&a.h).unwrap();
    assert!(a.env.service.writer_fence.ready());
    let events = a.events.take();
    assert_eq!(count(&events, "settle_spool "), 1);
    assert_eq!(count(&events, "settle_uploads "), 1);
    assert_eq!(a.spools().len(), 1);
}

/// Port section, item 6, the port-mandatory flip (it lands in the same
/// batch as C's CR-S3-7 wiring): a disposable runtime without a port
/// refuses its archive work 503 `writer_attempt_work_unavailable` before
/// any effect. No spool, no reservation, no store write and no head; only
/// the runtime's own status in `state.json` records the failure. The latch
/// stays closed. The worker's first baseline fails the same way.
#[test]
fn b2_a_port_less_disposable_runtime_refuses_before_any_effect() {
    let a = attempt(0x59, Port::None);
    let objects = |store: &Memory| store.list("").unwrap();
    let files = tree(&a.backup_state());
    let stores = (
        objects(&a.env.meta),
        objects(&a.env.data),
        a.store.read().unwrap(),
    );
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_attempt_work_unavailable"
        ),
        "{error:?}"
    );
    a.runtime.initial_base(&a.h);
    let after = tree(&a.backup_state());
    retained(&files, &after, "a refused run");
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        files.keys().collect::<Vec<_>>(),
        "no spool and no other new file"
    );
    let unchanged = (
        objects(&a.env.meta),
        objects(&a.env.data),
        a.store.read().unwrap(),
    );
    assert_eq!(unchanged, stores, "no object and no head");
    assert_eq!(a.events.take(), Vec::<String>::new(), "no store write");
    let refused = write(&a.env, 1).expect_err("the latch stays closed");
    assert_eq!(
        crate::commit_refusal(&refused),
        Some(crate::CommitRefusal::ArchiveNotReady)
    );
}

// ------------------------------------------------------- uploads (item 2)

/// Port section, item 2: an HA baseline registers its database and bundle
/// objects and its manifest, each with its exact role, SHA-256 and bytes,
/// before any write of its set. It settles them confirmed, with the head
/// its CAS advanced to.
#[test]
fn b2_baseline_registers_every_object_before_its_first_write() {
    let a = attempt(0x5a, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    let events = a.events.take();
    let base = head(&a.store).unwrap();
    let batches = a.port().batches.lock().unwrap().clone();
    let [(batch, _, settled)] = batches.as_slice() else {
        panic!("one batch expected: {batches:?}");
    };
    assert_eq!(
        (batch.kind, batch.set_id.as_str()),
        (UploadKind::Baseline, base.set_id.as_str())
    );
    let names: BTreeSet<String> = batch.objects.iter().map(|o| o.name.clone()).collect();
    assert_eq!(names, created_data(&events), "exactly the objects written");
    let roles: BTreeSet<&str> = batch.objects.iter().map(|o| o.role).collect();
    assert_eq!(
        roles,
        BTreeSet::from([cloud::ROLE_DATABASE, cloud::ROLE_BUNDLE, ROLE_MANIFEST])
    );
    for object in &batch.objects {
        let bytes = a.env.data.raw(&object.name).unwrap();
        assert_eq!(
            (object.bytes, object.sha256.clone()),
            (bytes.len() as u64, format!("{:x}", Sha256::digest(&bytes))),
            "{}",
            object.name
        );
    }
    let register = at(&events, "register_uploads ");
    let set_dir = format!("sets/{}/", base.set_id);
    for (position, event) in events.iter().enumerate() {
        if event.contains(" put ") && event.contains(&set_dir) {
            assert!(register < position, "{event} precedes the registration");
        }
    }
    let settled = settled.clone().expect("settled");
    assert_eq!(
        settled.confirmed.iter().cloned().collect::<BTreeSet<_>>(),
        names
    );
    assert_eq!(settled.head, HeadOutcome::Advanced(base));
}

/// Port section, item 2: an HA checkpoint registers its segment, bundle
/// and index objects before its first write, and settles them confirmed,
/// with the head it advanced to. Checkpoints spool nothing.
#[test]
fn b2_checkpoint_registers_its_uploads_before_its_first_write() {
    let a = attempt(0x5b, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    a.events.take();
    a.runtime.archive_now(&a.h).unwrap();
    let events = a.events.take();
    let tip = head(&a.store).unwrap();
    assert!(tip.index_sha256.is_some());
    assert_eq!(count(&events, "reserve_spool "), 0, "{events:#?}");
    let batches = a.port().batches.lock().unwrap().clone();
    let (batch, _, settled) = batches.last().unwrap();
    assert_eq!(batch.kind, UploadKind::Checkpoint);
    let names: BTreeSet<String> = batch.objects.iter().map(|o| o.name.clone()).collect();
    assert_eq!(names, created_data(&events), "exactly the objects written");
    assert_eq!(names.len(), 3);
    let roles: BTreeSet<&str> = batch.objects.iter().map(|o| o.role).collect();
    assert_eq!(
        roles,
        BTreeSet::from([
            cloud::archive::ROLE_SEGMENT,
            cloud::archive::ROLE_ARCHIVE_BUNDLE,
            "ha_archive_index"
        ])
    );
    let register = at(&events, "register_uploads ");
    let first_put = at(&events, "data put ");
    assert!(register < first_put, "{events:#?}");
    let settled = settled.clone().expect("settled");
    assert_eq!(settled.confirmed.len(), 3);
    assert_eq!(settled.head, HeadOutcome::Advanced(tip));
}

/// Port section, item 2: the settlement's head outcome. Only an unresolved
/// head CAS is unknown. A head CAS the store refused, and a set record that
/// was never confirmed (no CAS was tried), are not advanced.
#[test]
fn b2_upload_settlement_reports_the_head_outcome() {
    const AUTHORITY: &str = "vlite/prod/authority.json";
    let settled = |a: &Attempt| {
        let batches = a.port().batches.lock().unwrap().clone();
        batches.last().unwrap().2.clone().expect("settled")
    };
    let a = attempt(0x5c, Port::Own);
    unresolved_head_cas(&a.env);
    a.runtime.run_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::Unknown, 3)
    );

    let a = attempt(0x5d, Port::Own);
    unconfirmed_set_record(&a.env);
    a.runtime.run_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::NotAdvanced, 3)
    );

    let a = attempt(0x65, Port::Own);
    a.env.meta.fault(Op::Put, AUTHORITY, Fault::Refuse, 0, 1);
    a.runtime.run_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::NotAdvanced, 3),
        "a refused baseline CAS"
    );

    let a = attempt(0x5e, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    unresolved_head_cas(&a.env);
    a.runtime.archive_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::Unknown, 3)
    );

    let a = attempt(0x66, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    a.env.meta.fault(Op::Put, AUTHORITY, Fault::Refuse, 0, 1);
    a.runtime.archive_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::NotAdvanced, 3),
        "a refused checkpoint CAS"
    );

    // Only objects whose exact bytes were read back are confirmed.
    let a = attempt(0x67, Port::Own);
    a.env
        .data
        .fault(Op::Put, "manifest.json", Fault::Refuse, 0, 1);
    a.runtime.run_now(&a.h).unwrap_err();
    let outcome = settled(&a);
    assert_eq!(
        (outcome.head, outcome.confirmed.len()),
        (HeadOutcome::NotAdvanced, 2),
        "a refused baseline manifest"
    );

    let a = attempt(0x68, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    write(&a.env, 100).unwrap();
    a.env.data.fault(Op::Put, "/objects/", Fault::Refuse, 1, 1);
    a.runtime.archive_now(&a.h).unwrap_err();
    let batches = a.port().batches.lock().unwrap().clone();
    let (batch, _, outcome) = batches.last().unwrap();
    let outcome = outcome.clone().expect("settled");
    assert_eq!(
        (outcome.head, outcome.confirmed),
        (
            HeadOutcome::NotAdvanced,
            vec![batch.objects[0].name.clone()]
        ),
        "a refused second checkpoint upload"
    );
}

/// Port section, items 2 and 4: a refused registration returns before the
/// step's first write: `Capacity` is 507 `writer_image_space_insufficient`,
/// anything else 503 `writer_attempt_work_unavailable`. The spool made
/// before it stays.
#[test]
fn b2_a_refused_registration_writes_nothing() {
    for (nonce, refused, expected) in [
        (
            0x5f,
            Unknown::Persistence,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_attempt_work_unavailable",
            ),
        ),
        (
            0x60,
            Unknown::Capacity,
            (
                StatusCode::INSUFFICIENT_STORAGE,
                "writer_image_space_insufficient",
            ),
        ),
    ] {
        let a = attempt(nonce, Port::Own);
        a.port().script.lock().unwrap().register = Some(refused);
        let error = a.runtime.run_now(&a.h).unwrap_err();
        assert_eq!((error.status, error.code), expected, "{}", error.message);
        let events = a.events.take();
        assert!(
            !events
                .iter()
                .any(|event| event.contains(" put ") && event.contains("/sets/")),
            "{events:#?}"
        );
        assert_eq!(count(&events, "settle_uploads "), 0, "{events:#?}");
        assert_eq!(a.spools().len(), 1, "the spool stays");
    }
}

// -------------------------------------------------------- permits (item 3)

fn reservation(id: &str, revision: u64, bytes: u64, inodes: u64) -> Reservation {
    Reservation {
        id: id.into(),
        sample_revision: revision,
        peak: Peak {
            additional_bytes: bytes,
            inodes,
        },
    }
}

/// Port section, item 3, S2's A1 and A3: a permit binds the pre-claim
/// attempt (its nonce and E) and a reservation that covers the plan. Each
/// refusal is `Unknown::Invalid`, except a short peak, which is
/// `Unknown::Capacity`; a peak equal to the plan's need is admitted.
#[test]
fn b2_a_restore_permit_binds_the_attempt_and_covers_the_plan() {
    let plan = RestorePlan {
        database: 4096,
        bundle: 512,
        segments: 1024,
    };
    let base = HeadRef {
        epoch: 3,
        set_id: "20250101T000000Z-0123456789abcdef".into(),
        manifest_sha256: "a".repeat(64),
        index_sha256: None,
        sequence: 9,
        chain_sha256: "b".repeat(64),
    };
    let permit = |nonce: [u8; 16], epoch: u64, reserved: Reservation| {
        RestorePermit::new(
            AttemptNonce::new(nonce),
            epoch,
            base.clone(),
            plan,
            reserved,
            PathBuf::from("download"),
        )
        .err()
    };
    let needed = plan.needed();
    assert_eq!(permit([7; 16], 4, reservation("r", 1, needed, 1)), None);
    for (nonce, epoch, reserved, why) in [
        (
            [0; 16],
            4,
            reservation("r", 1, needed, 1),
            "an all-zero nonce",
        ),
        ([7; 16], 0, reservation("r", 1, needed, 1), "E = 0"),
        ([7; 16], 3, reservation("r", 1, needed, 1), "a base at E"),
        ([7; 16], 2, reservation("r", 1, needed, 1), "a base after E"),
        ([7; 16], 4, reservation("", 1, needed, 1), "an empty id"),
        (
            [7; 16],
            4,
            reservation("r", 0, needed, 1),
            "sample revision 0",
        ),
        ([7; 16], 4, reservation("r", 1, needed, 0), "no inode"),
    ] {
        assert!(
            matches!(permit(nonce, epoch, reserved), Some(Unknown::Invalid(_))),
            "{why}"
        );
    }
    assert_eq!(
        permit([7; 16], 4, reservation("r", 1, needed - 1, 1)),
        Some(Unknown::Capacity)
    );
}

/// Pool review 852b99d6: the permit's own boundary takes the plan's exact
/// peak, 2(D + S_seg) + B + 64 MiB, never `RestorePlan::needed`'s
/// saturating estimate. Whatever the reservation, a peak past `u64::MAX` is
/// `Unknown::Capacity`, wherever its sum overflows; a peak of exactly
/// `u64::MAX` is admitted by a reservation of `u64::MAX` and no less.
#[test]
fn b2_a_restore_permit_refuses_a_peak_beyond_u64() {
    let base = HeadRef {
        epoch: 3,
        set_id: "20250101T000000Z-0123456789abcdef".into(),
        manifest_sha256: "a".repeat(64),
        index_sha256: None,
        sequence: 9,
        chain_sha256: "b".repeat(64),
    };
    let permit = |plan: RestorePlan, reserved: u64| {
        RestorePermit::new(
            AttemptNonce::new([7; 16]),
            4,
            base.clone(),
            plan,
            reservation("r", 1, reserved, 1),
            PathBuf::from("download"),
        )
        .err()
    };
    let plan = |database: u64, segments: u64, bundle: u64| RestorePlan {
        database,
        bundle,
        segments,
    };
    let margin = crate::server::cloud_backup::RESTORE_SPACE_MARGIN;
    // 2 * top + 1 + margin == u64::MAX.
    let top = (u64::MAX - margin - 1) / 2;
    assert_eq!(permit(plan(top, 0, 1), u64::MAX), None, "exactly u64::MAX");
    assert_eq!(
        permit(plan(top, 0, 1), u64::MAX - 1),
        Some(Unknown::Capacity),
        "one byte short of u64::MAX"
    );
    for (over, why) in [
        (plan(u64::MAX, 1, 0), "D + S_seg (the review's probe)"),
        (plan(1 << 63, 0, 0), "2(D + S_seg)"),
        (plan(top, 0, margin + 2), "the bundle"),
        (plan(top, 0, 2), "the margin, one byte past u64::MAX"),
        (plan(top, 1, 0), "the margin, with S_seg counted twice"),
    ] {
        assert_eq!(over.needed(), u64::MAX, "{why}: the estimate saturates");
        assert_eq!(
            permit(over, u64::MAX),
            Some(Unknown::Capacity),
            "overflow at {why}"
        );
    }
}

/// A disposable writer whose head has checkpoints over a baseline larger
/// than its bundle: the first baseline, a larger second one, then a
/// checkpoint. Returns the head and its plan.
fn restorable(nonce: u8) -> (Attempt, HeadRef, RestorePlan) {
    let a = attempt(nonce, Port::Own);
    a.runtime.run_now(&a.h).unwrap();
    grow(&a.env, 100, 8);
    a.runtime.run_now(&a.h).unwrap();
    grow(&a.env, 200, 2);
    a.runtime.archive_now(&a.h).unwrap();
    let base = head(&a.store).unwrap();
    assert!(base.index_sha256.is_some());
    let plan = spied_sets(&a.env, &a.events).restore_plan(&base).unwrap();
    assert!(plan.database > plan.bundle && plan.segments > 0, "{plan:?}");
    a.events.take();
    (a, base, plan)
}

/// One permitted restore of `base` into `destination`, under its own pin.
fn restore(
    a: &Attempt,
    base: &HeadRef,
    plan: RestorePlan,
    destination: &FilePath,
) -> Result<(cloud::Fetched, Option<cloud::archive::Replayed>), ApiError> {
    let sets = spied_sets(&a.env, &a.events);
    let pin = sets
        .pin(&base.set_id, "b2 restore", cloud::PinKind::Operation, now())
        .unwrap();
    a.events.take();
    let permit = RestorePermit::new(
        AttemptNonce::new([0x99; 16]),
        base.epoch + 1,
        base.clone(),
        plan,
        reservation("restore", 1, plan.needed().max(1 << 40), 2),
        destination.to_path_buf(),
    )
    .unwrap();
    let restored = sets.restore_permitted(permit, &pin.id, None);
    let events = a.events.take();
    assert!(
        !events
            .iter()
            .any(|event| event.contains(" put ") || event.contains(" delete ")),
        "a restore writes nothing: {events:#?}"
    );
    sets.release(&base.set_id, &pin.id, now()).unwrap();
    restored
}

fn entries(dir: &FilePath) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read(entry.path()).unwrap_or_default(),
            )
        })
        .collect()
}

/// Port section, item 3: before creating anything, `restore_permitted`
/// requires an existing, real, empty destination (500 `internal_error`
/// otherwise) and a plan equal to the one re-derived from the base's
/// metadata (502 `cloud_set_corrupt` otherwise). The download then
/// refuses, still before creating anything, a record that no longer names
/// the base's manifest (502 `cloud_set_corrupt`).
#[test]
fn b2_restore_permitted_refuses_before_creating_anything() {
    let (a, base, plan) = restorable(0x61);
    FREE_BYTES.with(|free| free.set(Some(Some(u64::MAX))));
    let restores = a.root.path().join("restores");
    std::fs::create_dir(&restores).unwrap();

    let missing = restores.join("missing");
    let error = restore(&a, &base, plan, &missing).err().unwrap();
    assert_eq!(error.code, "internal_error", "{}", error.message);
    assert!(!missing.exists());

    let full = restores.join("full");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("kept"), b"kept").unwrap();
    let error = restore(&a, &base, plan, &full).err().unwrap();
    assert_eq!(error.code, "internal_error", "{}", error.message);
    assert_eq!(
        entries(&full),
        BTreeMap::from([("kept".to_owned(), b"kept".to_vec())])
    );

    #[cfg(unix)]
    {
        let target = restores.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = restores.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let error = restore(&a, &base, plan, &link).err().unwrap();
        assert_eq!(error.code, "internal_error", "{}", error.message);
        assert!(entries(&target).is_empty());
    }

    for (changed, why) in [
        (
            RestorePlan {
                database: plan.database + 1,
                ..plan
            },
            "database",
        ),
        (
            RestorePlan {
                bundle: plan.bundle + 1,
                ..plan
            },
            "bundle",
        ),
        (
            RestorePlan {
                segments: plan.segments + 1,
                ..plan
            },
            "segments",
        ),
    ] {
        let destination = restores.join(why);
        std::fs::create_dir(&destination).unwrap();
        let error = restore(&a, &base, changed, &destination).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::BAD_GATEWAY, "cloud_set_corrupt"),
            "{why}: {}",
            error.message
        );
        assert!(entries(&destination).is_empty(), "{why}");
    }

    // The base's record and manifest change after the plan check, before
    // the download reads them: the record now names a manifest of the same
    // content under another SHA-256. The download's own permit check
    // refuses before it creates anything.
    let index = base.index_sha256.clone().unwrap();
    let (meta, data, set_id) = (a.env.meta.clone(), a.env.data.clone(), base.set_id.clone());
    a.env
        .data
        .hook(Op::Get, &format!("objects/{index}"), move || {
            let manifest_key = format!("{PREFIX}sets/{set_id}/manifest.json");
            let record_key = format!("{PREFIX}sets/{set_id}/record.json");
            let manifest: Value =
                serde_json::from_slice(&data.raw(&manifest_key).unwrap()).unwrap();
            let compact = serde_json::to_vec(&manifest).unwrap();
            let mut record: Value =
                serde_json::from_slice(&meta.raw(&record_key).unwrap()).unwrap();
            record["manifest_sha256"] = format!("{:x}", Sha256::digest(&compact)).into();
            data.set_raw(&manifest_key, &compact);
            meta.set_raw(&record_key, &serde_json::to_vec_pretty(&record).unwrap());
        });
    let destination = restores.join("changed");
    std::fs::create_dir(&destination).unwrap();
    let error = restore(&a, &base, plan, &destination).err().unwrap();
    assert_eq!(
        (error.status, error.code),
        (StatusCode::BAD_GATEWAY, "cloud_set_corrupt"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("differs from its restore plan"),
        "{}",
        error.message
    );
    assert!(entries(&destination).is_empty());
}

/// Port section, item 3, S2's A2 and the coordinator's condition: both of
/// `restore_permitted`'s space checks are strict, at exact equality.
/// - Before the download, the measured free space must cover
///   `plan.needed()`: one byte short or unmeasurable refuses 507
///   `writer_image_space_insufficient`, and nothing is created.
/// - Before the replay, it must cover `plan.needed()` less the bytes
///   allocated under the destination. The database is larger than the
///   bundle, so the legacy replay formula would refuse at equality. One
///   byte short or unmeasurable refuses, and the downloaded baseline is not
///   extended.
/// - At equality for both, the base is restored to its exact head.
#[test]
fn b2_restore_permitted_space_checks_are_strict_at_exact_equality() {
    let (a, base, plan) = restorable(0x62);
    let needed = plan.needed();
    let bundle = baseline_object(&a.env, &base.set_id, cloud::ROLE_BUNDLE);
    let baseline = a
        .env
        .data
        .raw(&baseline_object(&a.env, &base.set_id, cloud::ROLE_DATABASE))
        .unwrap();
    let restores = a.root.path().join("restores");
    std::fs::create_dir(&restores).unwrap();
    let space = (
        StatusCode::INSUFFICIENT_STORAGE,
        "writer_image_space_insufficient",
    );

    for (free, why) in [(Some(needed - 1), "short"), (None, "unmeasurable")] {
        let destination = restores.join(format!("download-{why}"));
        std::fs::create_dir(&destination).unwrap();
        FREE_BYTES.with(|cell| cell.set(Some(free)));
        let error = restore(&a, &base, plan, &destination).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            space,
            "download {why}: {}",
            error.message
        );
        assert!(entries(&destination).is_empty(), "download {why}");
    }

    // Before the replay: the free space is set once the download is done,
    // when the fetch reads the baseline's bundle.
    let replay = |destination: &FilePath, short: Option<u64>| {
        FREE_BYTES.with(|cell| cell.set(Some(Some(needed))));
        let destination = destination.to_path_buf();
        a.env.data.hook(Op::Get, &bundle, move || {
            let free = short.map(|short| needed - allocated_under(&destination).unwrap() - short);
            FREE_BYTES.with(|cell| cell.set(Some(free)));
        });
    };
    for (short, why) in [(Some(1), "short"), (None, "unmeasurable")] {
        let destination = restores.join(format!("replay-{why}"));
        std::fs::create_dir(&destination).unwrap();
        replay(&destination, short);
        let error = restore(&a, &base, plan, &destination).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            space,
            "replay {why}: {}",
            error.message
        );
        assert_eq!(
            entries(&destination),
            BTreeMap::from([("database.vlite".to_owned(), baseline.clone())]),
            "replay {why}: the downloaded baseline is not extended"
        );
    }

    let destination = restores.join("exact");
    std::fs::create_dir(&destination).unwrap();
    replay(&destination, Some(0));
    let (fetched, replayed) = restore(&a, &base, plan, &destination).unwrap();
    let replayed = replayed.expect("the head has checkpoints");
    assert_eq!(fetched.record.set_id, base.set_id);
    assert_eq!(replayed.checkpoint.sequence, base.sequence);
    let detail = crate::maintenance::inspect_detail(&fetched.database).unwrap();
    assert_eq!(detail.inspection.commits, base.sequence);
}

// ------------------------------------------------------ zero-delete (item 5)

/// Port section, item 5 (decision 24(j) and the coordinator's ruling (b)).
/// At the real entrypoints (`run_now`, the archive cycle's checkpoint and
/// `restore_permitted`), nothing is deleted, renamed or truncated, except
/// the runtime's atomic replacement of `state.json`. A failed state write
/// keeps its temp. The tree spy runs everywhere; the event spy runs where
/// the kernel reports events (Linux).
#[test]
fn b2_zero_delete_at_the_real_entrypoints() {
    let a = attempt(0x63, Port::Own);
    let state = a.backup_state();
    #[cfg(target_os = "linux")]
    let mut watch = inotify::Watch::new(&[&state, &a.staging()]);

    let before = tree(&state);
    a.runtime.run_now(&a.h).unwrap();
    let after = tree(&state);
    retained(&before, &after, "run_now");
    assert_eq!(a.spools().len(), 1);
    #[cfg(target_os = "linux")]
    inotify::check(&watch.drain(), &state, "run_now");

    write(&a.env, 100).unwrap();
    let before = tree(&state);
    a.runtime.archive_now(&a.h).unwrap();
    retained(&before, &tree(&state), "checkpoint");
    #[cfg(target_os = "linux")]
    inotify::check(&watch.drain(), &state, "checkpoint");

    // A state write that fails after its temp is written keeps the temp.
    let before = tree(&state);
    WRITE_FAULT.with(|fault| fault.set(Some(false)));
    let error = a.runtime.run_now(&a.h).unwrap_err();
    assert_eq!(error.code, "internal_error", "{}", error.message);
    let after = tree(&state);
    retained(&before, &after, "failed state write");
    assert_eq!(
        after.get(FilePath::new("state.json")),
        before.get(FilePath::new("state.json"))
    );
    let temps: Vec<&PathBuf> = after
        .keys()
        .filter(|path| {
            let name = path.to_string_lossy();
            name.starts_with(".state.json.") && name.ends_with(".tmp")
        })
        .collect();
    assert_eq!(
        temps.len(),
        1,
        "the failed write's temp is kept: {after:#?}"
    );
    #[cfg(target_os = "linux")]
    inotify::check(&watch.drain(), &state, "failed state write");

    let events = a.events.take();
    assert!(
        !events.iter().any(|event| event.contains(" delete ")),
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .filter(|event| event.starts_with("data put "))
            .all(|event| event.starts_with("data put create ")),
        "{events:#?}"
    );

    let (a, base, plan) = restorable(0x64);
    let destination = a.root.path().join("download");
    std::fs::create_dir(&destination).unwrap();
    FREE_BYTES.with(|free| free.set(Some(Some(u64::MAX))));
    #[cfg(target_os = "linux")]
    let mut watch = inotify::Watch::new(&[&destination]);
    restore(&a, &base, plan, &destination).unwrap();
    #[cfg(target_os = "linux")]
    {
        let created = inotify::check(&watch.drain(), &state, "restore_permitted");
        assert!(
            created.contains(&(destination.clone(), "database.vlite".to_owned())),
            "{created:?}"
        );
    }
    assert_eq!(
        entries(&destination).keys().collect::<Vec<_>>(),
        ["database.vlite"]
    );
}
