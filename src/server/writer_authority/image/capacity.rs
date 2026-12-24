#![allow(dead_code)] // C2 wires this adapter into startup and the reservation ports.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Root;
use crate::server::{
    cloud_backup::archive::RestorePlan,
    image_quarantine::{
        CapacityReservation, CapacitySample, Evidence, MeasurementProfile, Peak, Reservation,
        Unknown,
    },
};

pub(in crate::server) const CAPACITY_SCHEMA: &str = "vlite.writer-image-capacity/1";
pub(in crate::server) const PENDING_PROFILE: &str = "aca-pending-v1";
pub(in crate::server) const MAX_CAPACITY_FILE_BYTES: u64 = 16 * 1024;
pub(in crate::server) const CAPACITY_DIR: &str = "capacity-v1";
pub(in crate::server::writer_authority) const MAX_LEDGER_BYTES: u64 = 1024 * 1024;
pub(in crate::server::writer_authority) const MAX_VOLUME_BYTES: u64 = 4 * 1024;
const MAX_WALK_ENTRIES: usize = 100_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Platform {
    pub os: String,
    pub architecture: String,
    pub filesystem: String,
    pub binary_sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct RestoreEnvelope {
    pub max_database_bytes: u64,
    pub max_bundle_bytes: u64,
    pub max_replay_segment_bytes: u64,
    pub max_restored_bytes: u64,
    pub additional_peak_bytes: u64,
    pub additional_peak_inodes: u64,
}

#[derive(Clone, Debug)]
pub(in crate::server) struct CapacityFile {
    pub measurement_profile_id: String,
    pub measurement_sha256: String,
    pub platform: Platform,
    pub budget_bytes: u64,
    pub overhead_bytes: u64,
    pub free_reserve_bytes: u64,
    pub restore_envelope: RestoreEnvelope,
    pub file_sha256: String,
    /// The exact bytes parsed, which `file_sha256` hashes (decision 41: a
    /// restored attempt publishes them before its claim).
    bytes: Vec<u8>,
}

impl CapacityFile {
    pub(in crate::server) fn load(path: &Path) -> Result<Self, String> {
        let metadata =
            fs::symlink_metadata(path).map_err(|_| invalid("cannot inspect capacity file"))?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(invalid("capacity input is not a regular file"));
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options
            .open(path)
            .map_err(|_| invalid("cannot open capacity file"))?;
        if !file
            .metadata()
            .map_err(|_| invalid("cannot inspect capacity file"))?
            .is_file()
        {
            return Err(invalid("capacity input is not a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_CAPACITY_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("cannot read capacity file"))?;
        Self::parse(&bytes)
    }

    pub(in crate::server) fn parse(bytes: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            schema: String,
            writer_profile: String,
            measurement_profile_id: String,
            measurement_sha256: String,
            platform: Platform,
            budget_bytes: u64,
            overhead_bytes: u64,
            free_reserve_bytes: u64,
            restore_envelope: RestoreEnvelope,
        }
        if bytes.len() as u64 > MAX_CAPACITY_FILE_BYTES {
            return Err(invalid("capacity file exceeds size limit"));
        }
        let input: Input =
            serde_json::from_slice(bytes).map_err(|_| invalid("malformed capacity document"))?;
        if input.schema != CAPACITY_SCHEMA
            || input.writer_profile != "disposable-v1"
            || !identifier(&input.measurement_profile_id)
            || !hex(&input.measurement_sha256, 64)
            || !hex(&input.platform.binary_sha256, 64)
            || input.budget_bytes == 0
            || input.restore_envelope.additional_peak_inodes == 0
            || input.restore_envelope.max_restored_bytes < input.restore_envelope.max_database_bytes
        {
            return Err(invalid("invalid capacity fields"));
        }
        Ok(Self {
            measurement_profile_id: input.measurement_profile_id,
            measurement_sha256: input.measurement_sha256,
            platform: input.platform,
            budget_bytes: input.budget_bytes,
            overhead_bytes: input.overhead_bytes,
            free_reserve_bytes: input.free_reserve_bytes,
            restore_envelope: input.restore_envelope,
            file_sha256: digest(bytes),
            bytes: bytes.to_vec(),
        })
    }

    /// The exact bytes this file was parsed from.
    pub(in crate::server) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(in crate::server) fn measurement(&self) -> MeasurementProfile {
        MeasurementProfile {
            measurement_profile_id: self.measurement_profile_id.clone(),
            capacity_profile_digest: self.file_sha256.clone(),
        }
    }

    pub(in crate::server) fn check_platform(&self, root: &Root) -> Evidence<()> {
        self.check_platform_path(root.path())
    }

    /// One bounded allocation, never a search for the filesystem's limit.
    /// This proves present fit only; the ledger still checks every reservation.
    pub(in crate::server) fn check_pending_storage(&self, path: &Path) -> Evidence<()> {
        if self.measurement_profile_id != PENDING_PROFILE
            || self.platform.filesystem != "ext4"
            || self.budget_bytes != 128 << 20
            || self.free_reserve_bytes != 8 << 20
            || fresh_binary_sha256().as_ref() != Some(&self.platform.binary_sha256)
        {
            return Err(Unknown::Invalid("unsupported Pending writer capacity"));
        }
        self.check_platform_path(path)?;
        #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
        return Err(Unknown::Invalid("Linux amd64 is required"));
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
            let bytes = self.budget_bytes + self.free_reserve_bytes;
            let root = open_root(path)?;
            let opened = format!("/proc/self/fd/{}", root.as_raw_fd());
            if !fs::read_link(&opened).is_ok_and(|actual| actual == path) {
                return Err(Unknown::Invalid("Pending storage path changed"));
            }
            let stat = opened_statfs(&root)?;
            if stat.f_type != libc::EXT4_SUPER_MAGIC
                || stat.f_bsize <= 0
                || stat.f_bavail.saturating_mul(stat.f_bsize as u64) < 2 * bytes
            {
                return Err(Unknown::Capacity);
            }
            // An unnamed file on the opened volume cannot survive process death.
            let file = tempfile::tempfile_in(opened)
                .map_err(|_| Unknown::Unreadable("Pending allocation file"))?;
            // SAFETY: the fd is live and the fixed length fits Linux off_t.
            if unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, bytes as libc::off_t) } != 0 {
                return Err(Unknown::Capacity);
            }
            file.sync_all().map_err(|_| Unknown::Persistence)?;
            let metadata = file.metadata().map_err(|_| Unknown::Persistence)?;
            if metadata.nlink() != 0
                || metadata.len() != bytes
                || metadata.blocks().saturating_mul(512) < bytes
            {
                return Err(Unknown::Capacity);
            }
            Ok(())
        }
    }

    fn check_platform_path(&self, root: &Path) -> Evidence<()> {
        let mismatch = Unknown::Invalid("capacity platform drift");
        let observed = observe_platform(root)?;
        if self.platform.os != observed.os
            || self.platform.architecture != observed.architecture
            || self.platform.filesystem != observed.filesystem
            || self.platform.binary_sha256 != observed.binary_sha256
        {
            return Err(mismatch);
        }
        Ok(())
    }

    pub(in crate::server) fn restore_peak(&self, plan: &RestorePlan) -> Evidence<Peak> {
        let e = &self.restore_envelope;
        let restored = plan
            .database
            .checked_add(plan.segments)
            .ok_or(Unknown::Capacity)?;
        // RestorePlan::needed saturates; prove its arithmetic before consulting it.
        restored
            .checked_mul(2)
            .and_then(|v| v.checked_add(plan.bundle))
            .and_then(|v| v.checked_add(crate::server::cloud_backup::RESTORE_SPACE_MARGIN))
            .ok_or(Unknown::Capacity)?;
        if plan.database > e.max_database_bytes
            || plan.bundle > e.max_bundle_bytes
            || plan.segments > e.max_replay_segment_bytes
            || restored > e.max_restored_bytes
            || plan.needed() > e.additional_peak_bytes
        {
            return Err(Unknown::Capacity);
        }
        Ok(Peak {
            additional_bytes: e.additional_peak_bytes,
            inodes: e.additional_peak_inodes,
        })
    }
}

pub(in crate::server) fn observe_platform(root: &Path) -> Evidence<Platform> {
    let mismatch = Unknown::Invalid("capacity platform drift");
    let filesystem = filesystem(root).map_err(|_| mismatch.clone())?;
    Ok(Platform {
        os: std::env::consts::OS.into(),
        architecture: std::env::consts::ARCH.into(),
        filesystem,
        binary_sha256: running_binary_sha256().ok_or(mismatch)?,
    })
}

/// DD-009 decision 41 (s2-c): the S2 C protocol this binary implements: C1's
/// capacity file, ledger and volume records, the probe's measurement
/// manifest, C2's work journal, attempt history and membership records, and
/// their admission rules. Bump it with any change to one of them; an accepted
/// policy entry names it.
pub(in crate::server) const S2C_PROTOCOL: &str = "vlite.s2-c/1";

/// DD-009 decision 41: the SHA-256 of the running binary's file, hashed
/// afresh on every call for D9's `runtime()` reader, never from the memo.
/// On Linux it reads `/proc/self/exe`, the executing file itself even if its
/// path was since replaced.
pub(in crate::server) fn fresh_binary_sha256() -> Option<String> {
    #[cfg(test)]
    if let Some(path) = tests::executable() {
        return file_sha256(&path);
    }
    #[cfg(target_os = "linux")]
    let executable = PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let executable = std::env::current_exe().ok()?;
    file_sha256(&executable)
}

/// The SHA-256 of the running binary's file, hashed once per process: the
/// running image cannot change, and a test binary is hundreds of MiB. Only a
/// successful hash is kept; concurrent first callers wait for it.
pub(in crate::server) fn running_binary_sha256() -> Option<String> {
    static DIGEST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let mut digest = DIGEST.lock().ok()?;
    if digest.is_none() {
        *digest = Some(file_sha256(&std::env::current_exe().ok()?)?);
    }
    digest.clone()
}

fn file_sha256(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).ok()?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Some(format!("{:x}", hash.finalize()))
}

fn invalid(reason: &str) -> String {
    format!("writer_image_capacity_invalid: {reason}")
}

fn identifier(text: &str) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn nonce() -> Evidence<String> {
    for _ in 0..8 {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| Unknown::Unreadable("random source"))?;
        if bytes != [0; 16] {
            return Ok(bytes.iter().map(|b| format!("{b:02x}")).collect());
        }
    }
    Err(Unknown::Unreadable("zero random source"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    device: u64,
    inode: u64,
    filesystem_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VolumeRecord {
    schema: String,
    volume: String,
    device: u64,
    inode: u64,
    filesystem_id: String,
    created_unix_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Charge {
    id: String,
    owner: String,
    work: String,
    bytes: u64,
    inodes: u64,
    peak_bytes: u64,
    peak_inodes: u64,
    sample_revision: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: String,
    volume: String,
    file_sha256: String,
    revision: u64,
    reservations: Vec<Charge>,
}

#[derive(Clone)]
pub(in crate::server) struct Volume(Arc<VolumeInner>);

struct VolumeInner {
    root: PathBuf,
    identity: Identity,
    id: String,
    file: CapacityFile,
}

#[derive(Clone)]
pub(in crate::server) struct Work {
    volume: Volume,
    owner: String,
    work: String,
}

fn private_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).read(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn lock(file: &File, exclusive: bool) -> Evidence<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let result = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match result {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                #[cfg(test)]
                tests::waiting_for_lock();
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(Unknown::Changed),
            Err(std::fs::TryLockError::Error(_)) => return Err(Unknown::Unreadable("ledger lock")),
        }
    }
}

fn regular(path: &Path, writable: bool) -> Evidence<File> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Unknown::Missing("capacity metadata")
        } else {
            Unknown::Unreadable("capacity metadata")
        }
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(Unknown::Invalid("capacity metadata is not a regular file"));
    }
    let mut options = OpenOptions::new();
    options.read(true).write(writable);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| Unknown::Unreadable("capacity metadata"))?;
    if !file
        .metadata()
        .map_err(|_| Unknown::Unreadable("capacity metadata"))?
        .is_file()
    {
        return Err(Unknown::Invalid("capacity metadata is not a regular file"));
    }
    Ok(file)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Evidence<T> {
    let mut bytes = Vec::new();
    regular(path, false)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unknown::Unreadable("capacity metadata"))?;
    if bytes.len() as u64 > limit {
        return Err(Unknown::Invalid("capacity metadata size"));
    }
    serde_json::from_slice(&bytes).map_err(|_| Unknown::Invalid("capacity metadata JSON"))
}

fn check_lock_path(file: &File, path: &Path) -> Evidence<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file
            .metadata()
            .map_err(|_| Unknown::Unreadable("ledger lock"))?;
        let current =
            fs::symlink_metadata(path).map_err(|_| Unknown::Invalid("capacity lock replaced"))?;
        if opened.dev() != current.dev() || opened.ino() != current.ino() {
            return Err(Unknown::Invalid("capacity lock replaced"));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (file, path);
    Ok(())
}

impl Volume {
    pub(in crate::server) fn open(root: &Root, file: &CapacityFile) -> Evidence<Self> {
        Self::open_path(root.path(), file)
    }

    fn open_path(root: &Path, file: &CapacityFile) -> Evidence<Self> {
        let identity = identity(root)?;
        let directory = root.join(CAPACITY_DIR);
        match fs::symlink_metadata(&directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                for entry in fs::read_dir(root).map_err(|_| Unknown::Unreadable("root entries"))? {
                    if entry
                        .map_err(|_| Unknown::Unreadable("root entry"))?
                        .file_name()
                        != CAPACITY_DIR
                    {
                        return Err(Unknown::Missing("unprovable volume lifetime"));
                    }
                }
            }
            Err(_) => return Err(Unknown::Unreadable("capacity directory")),
            Ok(_) => {}
        }
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        let initialized = match builder.create(&directory) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(_) => return Err(Unknown::Persistence),
        };
        let metadata = fs::symlink_metadata(&directory)
            .map_err(|_| Unknown::Unreadable("capacity directory"))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(Unknown::Invalid("capacity directory"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o077 != 0 {
                return Err(Unknown::Invalid("capacity directory permissions"));
            }
        }
        let lock_path = directory.join("ledger.lock");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut guard = if initialized {
            private_file(&lock_path).map_err(|_| Unknown::Persistence)?
        } else {
            loop {
                match regular(&lock_path, true) {
                    Err(Unknown::Missing(_)) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    result => break result?,
                }
            }
        };
        lock(&guard, true)?;
        check_lock_path(&guard, &lock_path)?;
        let volume_path = directory.join("volume.json");
        while !initialized
            && !volume_path
                .try_exists()
                .map_err(|_| Unknown::Unreadable("volume metadata"))?
        {
            if Instant::now() >= deadline {
                return Err(Unknown::Missing("volume metadata"));
            }
            drop(guard);
            std::thread::sleep(Duration::from_millis(5));
            guard = regular(&lock_path, true)?;
            lock(&guard, true)?;
            check_lock_path(&guard, &lock_path)?;
        }
        if self::identity(root)? != identity {
            return Err(Unknown::Invalid("volume identity"));
        }
        if initialized {
            for entry in fs::read_dir(root).map_err(|_| Unknown::Unreadable("root entries"))? {
                let entry = entry.map_err(|_| Unknown::Unreadable("root entry"))?;
                if entry.file_name() != CAPACITY_DIR {
                    return Err(Unknown::Missing("unprovable volume lifetime"));
                }
            }
            let record = VolumeRecord {
                schema: "vlite.writer-image-volume/1".into(),
                volume: nonce()?,
                device: identity.device,
                inode: identity.inode,
                filesystem_id: identity.filesystem_id.clone(),
                created_unix_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| Unknown::Persistence)?
                    .as_millis()
                    .try_into()
                    .map_err(|_| Unknown::Persistence)?,
            };
            let mut output = private_file(&volume_path).map_err(|_| Unknown::Persistence)?;
            output
                .write_all(&serde_json::to_vec(&record).map_err(|_| Unknown::Persistence)?)
                .and_then(|()| output.sync_all())
                .map_err(|_| Unknown::Persistence)?;
            let volume = Self(Arc::new(VolumeInner {
                root: root.into(),
                identity: identity.clone(),
                id: record.volume.clone(),
                file: file.clone(),
            }));
            volume.write_ledger(&Ledger {
                schema: "vlite.writer-image-ledger/1".into(),
                volume: record.volume,
                file_sha256: file.file_sha256.clone(),
                revision: 1,
                reservations: Vec::new(),
            })?;
            sync_dir(root)?;
        }
        let record: VolumeRecord = read_json(&volume_path, MAX_VOLUME_BYTES)?;
        if record.schema != "vlite.writer-image-volume/1"
            || !hex(&record.volume, 32)
            || record.volume.bytes().all(|b| b == b'0')
            || record.device != identity.device
            || record.inode != identity.inode
            || record.filesystem_id != identity.filesystem_id
        {
            return Err(Unknown::Invalid("volume identity"));
        }
        let volume = Self(Arc::new(VolumeInner {
            root: root.into(),
            identity,
            id: record.volume,
            file: file.clone(),
        }));
        volume.read_ledger()?;
        Ok(volume)
    }

    pub(in crate::server) fn id(&self) -> &str {
        &self.0.id
    }

    /// The capacity file this volume was opened with.
    pub(in crate::server) fn file(&self) -> &CapacityFile {
        &self.0.file
    }

    /// One sample of the volume under its ledger's shared lock: its measured
    /// usage, the ledger's outstanding charges and the capacity file's limits.
    pub(in crate::server) fn sample(&self) -> Evidence<CapacitySample> {
        let _guard = self.locked(false)?;
        let ledger = self.read_ledger()?;
        self.check_binding(&ledger)?;
        self.sample_with(&ledger, measure(&self.0.root)?)
    }

    pub(in crate::server) fn work(&self, owner: &str, work: &str) -> Work {
        Work {
            volume: self.clone(),
            owner: owner.into(),
            work: work.into(),
        }
    }

    fn directory(&self) -> PathBuf {
        self.0.root.join(CAPACITY_DIR)
    }

    fn locked(&self, exclusive: bool) -> Evidence<File> {
        if identity(&self.0.root)? != self.0.identity {
            return Err(Unknown::Invalid("volume identity"));
        }
        let path = self.directory().join("ledger.lock");
        let file = regular(&path, true)?;
        lock(&file, exclusive)?;
        check_lock_path(&file, &path)?;
        if identity(&self.0.root)? != self.0.identity {
            return Err(Unknown::Invalid("volume identity"));
        }
        Ok(file)
    }

    fn read_ledger(&self) -> Evidence<Ledger> {
        let ledger: Ledger = read_json(&self.directory().join("ledger.json"), MAX_LEDGER_BYTES)?;
        let mut ids = std::collections::HashSet::new();
        if ledger.schema != "vlite.writer-image-ledger/1"
            || ledger.volume != self.id()
            || !hex(&ledger.file_sha256, 64)
            || ledger.revision == 0
            || ledger.reservations.iter().any(|r| {
                !hex(&r.id, 32)
                    || !hex(&r.owner, 32)
                    || !identifier(&r.work)
                    || !ids.insert(&r.id)
                    || r.bytes > r.peak_bytes
                    || r.inodes > r.peak_inodes
                    || r.peak_bytes == 0
                    || r.peak_inodes == 0
                    || r.sample_revision == 0
                    || r.sample_revision >= ledger.revision
            })
        {
            return Err(Unknown::Invalid("capacity ledger"));
        }
        totals(&ledger).map_err(|_| Unknown::Invalid("capacity ledger"))?;
        Ok(ledger)
    }

    fn write_ledger(&self, ledger: &Ledger) -> Evidence<()> {
        let bytes = serde_json::to_vec(ledger).map_err(|_| Unknown::Persistence)?;
        // S3's review of C1'' (ruling 6): a full ledger, not a full volume.
        if bytes.len() as u64 > MAX_LEDGER_BYTES {
            return Err(Unknown::Invalid("capacity ledger full"));
        }
        let directory = self.directory();
        let temporary = directory.join(format!("ledger.json.{}.tmp", &nonce()?[..16]));
        let mut file = private_file(&temporary).map_err(|_| Unknown::Persistence)?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| Unknown::Persistence)?;
        fs::rename(&temporary, directory.join("ledger.json")).map_err(|_| Unknown::Persistence)?;
        sync_dir(&directory)?;
        if self.read_ledger().map_err(|_| Unknown::Persistence)? != *ledger {
            return Err(Unknown::Persistence);
        }
        Ok(())
    }

    fn sample_with(&self, ledger: &Ledger, measured: Usage) -> Evidence<CapacitySample> {
        let (reserved, reserved_inodes) = totals(ledger)?;
        Ok(CapacitySample {
            writer_profile: "disposable-v1".into(),
            volume: self.id().into(),
            used: measured.used,
            reserved,
            overhead: self.0.file.overhead_bytes,
            budget: self.0.file.budget_bytes,
            available_bytes: measured.available_bytes,
            available_inodes: measured.available_inodes,
            reserved_inodes,
            free_reserve: self.0.file.free_reserve_bytes,
            revision: ledger.revision,
            measurement: Some(self.0.file.measurement()),
        })
    }

    fn check_binding(&self, ledger: &Ledger) -> Evidence<()> {
        if ledger.file_sha256 != self.0.file.file_sha256
            && ledger
                .reservations
                .iter()
                .any(|r| r.bytes > 0 || r.inodes > 0)
        {
            return Err(Unknown::Invalid("capacity file mismatch"));
        }
        Ok(())
    }

    pub(in crate::server) fn release(
        &self,
        reservation: &str,
        bytes: u64,
        inodes: u64,
    ) -> Evidence<()> {
        if bytes == 0 && inodes == 0 {
            return Err(Unknown::Invalid("empty release"));
        }
        let _guard = self.locked(true)?;
        let mut ledger = self.read_ledger()?;
        let record = ledger
            .reservations
            .iter_mut()
            .find(|r| r.id == reservation)
            .ok_or(Unknown::Missing("capacity reservation"))?;
        if bytes > record.bytes || inodes > record.inodes {
            return Err(Unknown::Invalid("over-release"));
        }
        record.bytes -= bytes;
        record.inodes -= inodes;
        ledger.reservations.retain(|r| r.bytes > 0 || r.inodes > 0);
        ledger.revision = ledger.revision.checked_add(1).ok_or(Unknown::Persistence)?;
        self.write_ledger(&ledger)
    }

    pub(in crate::server) fn outstanding(&self, reservation: &str) -> Evidence<Peak> {
        let _guard = self.locked(false)?;
        let ledger = self.read_ledger()?;
        let record = ledger
            .reservations
            .iter()
            .find(|r| r.id == reservation)
            .ok_or(Unknown::Missing("capacity reservation"))?;
        Ok(Peak {
            additional_bytes: record.bytes,
            inodes: record.inodes,
        })
    }
}

fn totals(ledger: &Ledger) -> Evidence<(u64, u64)> {
    ledger
        .reservations
        .iter()
        .try_fold((0u64, 0u64), |(bytes, inodes), r| {
            Ok((
                bytes.checked_add(r.bytes).ok_or(Unknown::Capacity)?,
                inodes.checked_add(r.inodes).ok_or(Unknown::Capacity)?,
            ))
        })
}

impl CapacityReservation for Work {
    fn sample(&self) -> Evidence<CapacitySample> {
        self.volume.sample()
    }

    fn reserve_atomic(&self, sample: &CapacitySample, peak: &Peak) -> Evidence<Reservation> {
        if !hex(&self.owner, 32)
            || !identifier(&self.work)
            || peak.additional_bytes == 0
            || peak.inodes == 0
        {
            return Err(Unknown::Invalid("capacity reservation input"));
        }
        let _guard = self.volume.locked(true)?;
        let mut ledger = self.volume.read_ledger()?;
        if ledger.revision != sample.revision {
            return Err(Unknown::Changed);
        }
        self.volume.check_binding(&ledger)?;
        let expected = self.volume.sample_with(
            &ledger,
            Usage {
                used: sample.used,
                available_bytes: sample.available_bytes,
                available_inodes: sample.available_inodes,
                used_inodes: None,
            },
        )?;
        if expected != *sample {
            return Err(Unknown::Changed);
        }
        let fresh = self
            .volume
            .sample_with(&ledger, measure(&self.volume.0.root)?)?;
        admit(&fresh, peak)?;
        let id = nonce()?;
        ledger.reservations.push(Charge {
            id: id.clone(),
            owner: self.owner.clone(),
            work: self.work.clone(),
            bytes: peak.additional_bytes,
            inodes: peak.inodes,
            peak_bytes: peak.additional_bytes,
            peak_inodes: peak.inodes,
            sample_revision: sample.revision,
        });
        ledger.file_sha256 = self.volume.0.file.file_sha256.clone();
        ledger.revision = ledger.revision.checked_add(1).ok_or(Unknown::Persistence)?;
        self.volume.write_ledger(&ledger)?;
        Ok(Reservation {
            id,
            sample_revision: sample.revision,
            peak: peak.clone(),
        })
    }
}

/// Decision 24(d)'s admission of `peak` on `sample`, equality admitted and
/// every sum checked: `U + R + peak + H <= C`, `R + peak + reserve <=
/// available bytes` and `R_inodes + peak inodes <= available inodes`. D9's
/// capacity readers (decision 41) admit with it too.
pub(in crate::server) fn admit(sample: &CapacitySample, peak: &Peak) -> Evidence<()> {
    let total = sample
        .used
        .checked_add(sample.reserved)
        .and_then(|v| v.checked_add(peak.additional_bytes))
        .and_then(|v| v.checked_add(sample.overhead))
        .ok_or(Unknown::Capacity)?;
    let free = sample
        .reserved
        .checked_add(peak.additional_bytes)
        .and_then(|v| v.checked_add(sample.free_reserve))
        .ok_or(Unknown::Capacity)?;
    let inodes = sample
        .reserved_inodes
        .checked_add(peak.inodes)
        .ok_or(Unknown::Capacity)?;
    if total > sample.budget || free > sample.available_bytes || inodes > sample.available_inodes {
        return Err(Unknown::Capacity);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) struct Measured {
    pub used: u64,
    pub available_bytes: u64,
    pub available_inodes: u64,
}

#[derive(Clone, Copy)]
pub(in crate::server::writer_authority) struct Usage {
    pub used: u64,
    pub available_bytes: u64,
    pub available_inodes: u64,
    /// Distinct inodes under the root, the root included, from the same
    /// bounded walk as `used`. `None` unless natively walked.
    pub used_inodes: Option<u64>,
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
type Injections = std::collections::HashMap<PathBuf, Option<Measured>>;
#[cfg(any(test, feature = "ha-fault-barriers"))]
static MEASUREMENTS: std::sync::LazyLock<std::sync::Mutex<Injections>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Injections::new()));

#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_measurement(root: &Path, measured: Option<Measured>) {
    MEASUREMENTS
        .lock()
        .expect("capacity measurement injection poisoned")
        .insert(injection_key(root), measured);
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
fn injection_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
static WALK_CAPS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<PathBuf, usize>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_walk_cap(root: &Path, cap: Option<usize>) {
    let mut caps = WALK_CAPS
        .lock()
        .expect("capacity walk cap injection poisoned");
    let key = injection_key(root);
    if let Some(cap) = cap {
        caps.insert(key, cap);
    } else {
        caps.remove(&key);
    }
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
type FilesystemInjections = std::collections::HashMap<PathBuf, Option<String>>;
#[cfg(any(test, feature = "ha-fault-barriers"))]
static FILESYSTEMS: std::sync::LazyLock<std::sync::Mutex<FilesystemInjections>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(FilesystemInjections::new()));

#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_filesystem(root: &Path, name: Option<&str>) {
    FILESYSTEMS
        .lock()
        .expect("capacity filesystem injection poisoned")
        .insert(injection_key(root), name.map(str::to_owned));
}

pub(in crate::server::writer_authority) fn measure(root: &Path) -> Evidence<Usage> {
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    if let Some(value) = MEASUREMENTS
        .lock()
        .map_err(|_| Unknown::Unreadable("measurement injection"))?
        .get(&injection_key(root))
    {
        return value
            .map(|m| Usage {
                used: m.used,
                available_bytes: m.available_bytes,
                available_inodes: m.available_inodes,
                used_inodes: None,
            })
            .ok_or(Unknown::Unreadable("injected measurement"));
    }
    native_measure(root)
}

fn sync_dir(path: &Path) -> Evidence<()> {
    super::sync_directory(path).map_err(|_| Unknown::Persistence)
}

#[cfg(target_os = "linux")]
fn open_root(root: &Path) -> Evidence<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(root)
        .map_err(|_| Unknown::Unreadable("opened root"))
}

#[cfg(target_os = "linux")]
fn statfs(root: &Path) -> Evidence<libc::statfs> {
    let file = open_root(root)?;
    opened_statfs(&file)
}

#[cfg(target_os = "linux")]
fn opened_statfs(file: &File) -> Evidence<libc::statfs> {
    use std::os::fd::AsRawFd;
    let mut value = std::mem::MaybeUninit::zeroed();
    // SAFETY: the live directory fd and output buffer are valid for fstatfs.
    if unsafe { libc::fstatfs(file.as_raw_fd(), value.as_mut_ptr()) } != 0 {
        return Err(Unknown::Unreadable("filesystem identity"));
    }
    // SAFETY: fstatfs succeeded and initialized the buffer.
    Ok(unsafe { value.assume_init() })
}

#[cfg(target_os = "linux")]
fn identity(root: &Path) -> Evidence<Identity> {
    use std::os::unix::fs::MetadataExt;
    let file = open_root(root)?;
    let metadata = file
        .metadata()
        .map_err(|_| Unknown::Unreadable("root identity"))?;
    let stat = opened_statfs(&file)?;
    // SAFETY: f_fsid is an initialized Linux fsid_t (two 32-bit integers).
    let bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!(stat.f_fsid).cast::<u8>(),
            std::mem::size_of_val(&stat.f_fsid),
        )
    };
    Ok(Identity {
        device: metadata.dev(),
        inode: metadata.ino(),
        filesystem_id: bytes.iter().map(|b| format!("{b:02x}")).collect(),
    })
}

#[cfg(not(target_os = "linux"))]
fn identity(root: &Path) -> Evidence<Identity> {
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    {
        let canonical = fs::canonicalize(root).map_err(|_| Unknown::Unreadable("root identity"))?;
        Ok(Identity {
            device: 0,
            inode: 0,
            filesystem_id: canonical.to_string_lossy().into_owned(),
        })
    }
    #[cfg(not(any(test, feature = "ha-fault-barriers")))]
    {
        let _ = root;
        Err(Unknown::Unreadable("Linux volume identity required"))
    }
}

fn filesystem(root: &Path) -> Evidence<String> {
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    if let Some(value) = FILESYSTEMS
        .lock()
        .map_err(|_| Unknown::Unreadable("filesystem injection"))?
        .get(&injection_key(root))
    {
        return value
            .clone()
            .ok_or(Unknown::Unreadable("injected filesystem"));
    }
    native_filesystem(root)
}

#[cfg(target_os = "linux")]
fn native_filesystem(root: &Path) -> Evidence<String> {
    let magic = statfs(root)?.f_type as u32 as u64;
    Ok(match magic {
        0xef53 => "ext4".into(),
        0x58465342 => "xfs".into(),
        0x01021994 => "tmpfs".into(),
        0x794c7630 => "overlay".into(),
        0x9123683e => "btrfs".into(),
        _ => format!("0x{magic:x}"),
    })
}

#[cfg(not(target_os = "linux"))]
fn native_filesystem(_: &Path) -> Evidence<String> {
    Err(Unknown::Unreadable("Linux filesystem identity required"))
}

#[cfg(target_os = "linux")]
fn native_measure(root: &Path) -> Evidence<Usage> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    let directory = open_root(root)?;
    let device = directory
        .metadata()
        .map_err(|_| Unknown::Unreadable("root metadata"))?
        .dev();
    let cap = MAX_WALK_ENTRIES;
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    let cap = WALK_CAPS
        .lock()
        .map_err(|_| Unknown::Unreadable("walk cap injection"))?
        .get(&injection_key(root))
        .copied()
        .unwrap_or(cap);
    let (used, used_inodes) = walk(root, device, cap, entry_metadata)?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the directory fd and output buffer are valid for fstatvfs.
    if unsafe { libc::fstatvfs(directory.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(Unknown::Unreadable("volume availability"));
    }
    // SAFETY: fstatvfs succeeded and initialized the buffer.
    let stat = unsafe { stat.assume_init() };
    availability(
        used,
        used_inodes,
        stat.f_bavail,
        stat.f_frsize,
        stat.f_favail,
        stat.f_files,
    )
}

fn availability(
    used: u64,
    used_inodes: u64,
    blocks: u64,
    size: u64,
    inodes: u64,
    files: u64,
) -> Evidence<Usage> {
    if files == 0 {
        return Err(Unknown::Unreadable("unmeasurable inode availability"));
    }
    Ok(Usage {
        used,
        available_bytes: blocks
            .checked_mul(size)
            .ok_or(Unknown::Unreadable("availability overflow"))?,
        available_inodes: inodes,
        used_inodes: Some(used_inodes),
    })
}

struct Entry {
    device: u64,
    inode: u64,
    blocks: u64,
    directory: bool,
}

#[cfg(target_os = "linux")]
fn entry_metadata(path: &Path) -> Evidence<Entry> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path).map_err(|_| Unknown::Unreadable("volume entry"))?;
    Ok(Entry {
        device: metadata.dev(),
        inode: metadata.ino(),
        blocks: metadata.blocks(),
        directory: metadata.is_dir(),
    })
}

/// Allocated bytes and distinct inodes, the root included. A hardlink is
/// counted once; any other entry, a symlink included, is its own inode.
fn walk(
    root: &Path,
    device: u64,
    cap: usize,
    inspect: impl Fn(&Path) -> Evidence<Entry>,
) -> Evidence<(u64, u64)> {
    let mut pending = vec![root.to_path_buf()];
    let mut visited = std::collections::HashSet::new();
    let mut entries = 0usize;
    let mut used = 0u64;
    while let Some(path) = pending.pop() {
        entries += 1;
        if entries > cap {
            return Err(Unknown::Unreadable("volume entry limit"));
        }
        let metadata = inspect(&path)?;
        if metadata.device != device {
            return Err(Unknown::Invalid("volume crosses devices"));
        }
        if visited.insert((metadata.device, metadata.inode)) {
            used = metadata
                .blocks
                .checked_mul(512)
                .and_then(|v| used.checked_add(v))
                .ok_or(Unknown::Unreadable("volume usage overflow"))?;
            if metadata.directory {
                for entry in
                    fs::read_dir(path).map_err(|_| Unknown::Unreadable("volume subtree"))?
                {
                    if pending.len() >= cap - entries {
                        return Err(Unknown::Unreadable("volume entry limit"));
                    }
                    pending.push(
                        entry
                            .map_err(|_| Unknown::Unreadable("volume entry"))?
                            .path(),
                    );
                }
            }
        }
    }
    Ok((used, visited.len() as u64))
}

#[cfg(not(target_os = "linux"))]
fn native_measure(_: &Path) -> Evidence<Usage> {
    Err(Unknown::Unreadable(
        "measurement injection required off Linux",
    ))
}

pub(in crate::server) mod generator;
#[cfg(test)]
mod tests;
