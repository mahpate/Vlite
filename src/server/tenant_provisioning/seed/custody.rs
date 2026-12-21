//! The admin directory holds the only original; the operation store holds
//! a create-only commitment, never recoverable key material.
use super::*;
use crate::server::gateway_mode::ControlStateLock;
use std::fs::File;

pub(in super::super) mod delivery;
pub(in super::super) mod first_writer;
pub(in super::super) mod reader_token;
pub(in super::super) mod runtime;
pub(in super::super) mod validator;

fn refused() -> ApiError {
    conflict(
        "seed_key_custody_unproven",
        "the original key and its private admin custody cannot be verified; no replacement is generated",
    )
}

struct Bytes([u8; 32]);

impl Drop for Bytes {
    fn drop(&mut self) {
        crate::crypto::wipe(&mut self.0);
    }
}

pub(in super::super) struct Directory {
    handle: File,
    path: PathBuf,
}

impl Directory {
    /// Pin the private directory inode, and verify that it contains the
    /// very lock the admin holds. An unverified ACL is not a private ACL.
    #[cfg(target_os = "linux")]
    pub(in super::super) fn open(
        admin: Option<&(PathBuf, ControlStateLock)>,
    ) -> Result<Self, ApiError> {
        use std::os::fd::AsRawFd;
        let (path, lock) = admin.ok_or_else(refused)?;
        let handle = open_unfollowed(path, false).map_err(|_| refused())?;
        if !handle.metadata().is_ok_and(|m| m.is_dir())
            || facts(&handle).map_err(|_| refused())?.private != Some(true)
            // SMB can synthesize owner and mode bits; a private-looking
            // Azure Files directory is not private admin storage.
            || !matches!(
                crate::server::cloud_recovery::opened_filesystem(path, &handle),
                Ok(kind) if [libc::EXT4_SUPER_MAGIC as u32, libc::XFS_SUPER_MAGIC as u32,
                    libc::BTRFS_SUPER_MAGIC as u32].contains(&kind)
            )
        {
            return Err(refused());
        }
        let path = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
        let at = open_unfollowed(
            &path.join(crate::server::gateway_mode::CONTROL_STATE_LOCK),
            false,
        )
        .map_err(|_| refused())?;
        let at = facts(&at).map_err(|_| refused())?;
        if at.links != 1 || at.id != facts(&lock.file).map_err(|_| refused())?.id {
            return Err(refused());
        }
        Ok(Self { handle, path })
    }

    #[cfg(not(target_os = "linux"))]
    pub(in super::super) fn open(
        _: Option<&(PathBuf, ControlStateLock)>,
    ) -> Result<Self, ApiError> {
        Err(refused())
    }

    /// The private `tenant-seeds` staging directory inside the pinned admin
    /// directory, created owner-only if absent. Seeds are staged there
    /// beside the original that seals them; an encrypted seed may then be
    /// published to the seed handoff, but the original is never exported.
    pub(in super::super) fn seeds(&self) -> Result<PathBuf, ApiError> {
        let path = self.path.join("tenant-seeds");
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&path) {
            Ok(()) => Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(path),
            Err(_) => Err(refused()),
        }
    }

    /// Only admin create receives `accepted`; materialization can only
    /// reread. A crash before both objects are durable strands this create
    /// for reconciliation, never regenerates the first key.
    pub(in super::super) fn original(
        &self,
        ops: &Operations,
        loaded: &Loaded,
        profile: &aca::Profile,
        accepted: Option<&Accepted>,
    ) -> Result<Original, ApiError> {
        let intent = &loaded.intent;
        let op = &intent.operation_id;
        let reference = profile.seed_key_version().ok_or_else(refused)?;
        let writer = profile
            .resources()
            .iter()
            .find(|r| r.ownership == aca::Ownership::Owned && r.app)
            .ok_or_else(refused)?;
        if reference != aca::seed_key_reference(op)?
            || intent.request_digest
                != sha256_hex(&serde_json::to_vec(&intent.payload).map_err(|_| refused())?)
            || accepted.is_some_and(|a| a.intent != *intent)
            || facts(&self.handle).map_err(|_| refused())?.private != Some(true)
        {
            return Err(refused());
        }
        let mut binding = json!({
            "schema": "vlite.seed-key-custody/1",
            "operation_id": op,
            "tenant_id": intent.tenant_id,
            "request_digest": intent.request_digest,
            "writer": writer.resource,
            "reference": reference,
        });
        let tag = Sha256::digest(serde_json::to_vec(&binding).map_err(|_| refused())?);
        let mut record_for = |bytes: &Bytes| {
            binding["original_sha256"] = json!(sha256_hex(&bytes.0));
            serde_json::to_vec(&binding).map_err(|_| refused())
        };
        let path = self.path.join(format!("tenant-seed-{op}.key"));
        let record = ops.name(op, "seed-key-custody.json");
        if accepted.is_some_and(|a| a.created_here) {
            if ops.get(&record)?.is_some() {
                return Err(refused());
            }
            let mut bytes = Bytes([0; 32]);
            getrandom::fill(&mut bytes.0).map_err(|_| refused())?;
            let mut file =
                crate::server::cloud_backup::create_private_file(&path).map_err(|_| refused())?;
            file.write_all(&tag)
                .and_then(|_| file.write_all(&bytes.0))
                .and_then(|_| file.sync_all())
                .and_then(|_| self.handle.sync_all())
                .map_err(|_| refused())?;
            if !ops.create(&record, &record_for(&bytes)?)?
                && ops.get(&record)?.ok_or_else(refused)?.0 != record_for(&bytes)?
            {
                return Err(refused());
            }
        }
        let mut file = open_unfollowed(&path, false).map_err(|_| refused())?;
        let info = facts(&file).map_err(|_| refused())?;
        let meta = file.metadata().map_err(|_| refused())?;
        if !meta.is_file() || meta.len() != 64 || info.links != 1 || info.private != Some(true) {
            return Err(refused());
        }
        let mut header = [0; 32];
        file.read_exact(&mut header).map_err(|_| refused())?;
        if header[..] != tag[..] {
            return Err(refused());
        }
        let mut bytes = Bytes([0; 32]);
        file.read_exact(&mut bytes.0).map_err(|_| refused())?;
        if ops.get(&record)?.ok_or_else(refused)?.0 != record_for(&bytes)? {
            return Err(refused());
        }
        Ok(Original {
            bytes,
            reference: reference.to_owned(),
            writer: writer.resource.clone(),
        })
    }
}

pub(in super::super) struct Original {
    bytes: Bytes,
    reference: String,
    writer: String,
}

impl SeedKeySource for Original {
    fn resolve(&self, version: &str) -> Result<Option<ResolvedSeedKey>, ApiError> {
        if version != self.reference {
            return Err(refused());
        }
        Ok(Some(ResolvedSeedKey {
            secret_version: self.reference.clone(),
            key: EncryptionKey::from_bytes(self.bytes.0),
        }))
    }
}

impl Original {
    /// The lower-case hex projection the writer receives; the caller wipes it.
    fn encoded(&self) -> [u8; 64] {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = [0; 64];
        for (pair, &byte) in encoded.as_chunks_mut::<2>().0.iter_mut().zip(&self.bytes.0) {
            pair[0] = DIGITS[usize::from(byte >> 4)];
            pair[1] = DIGITS[usize::from(byte & 15)];
        }
        encoded
    }

    /// Commit to the exact ASCII bytes the writer must receive, without
    /// exporting the original to the CLI, its caller or the control worker.
    pub(in super::super) fn writer_binding(&self) -> Value {
        let mut encoded = self.encoded();
        let digest = sha256_hex(&encoded);
        crate::crypto::wipe(&mut encoded);
        json!({
            "reference": self.reference,
            "writer_resource": self.writer,
            "environment_variable": "VLITE_ENCRYPTION_KEY_HEX",
            "projected_sha256": digest,
        })
    }
}
