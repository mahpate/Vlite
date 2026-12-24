//! An operator decision in the locked directory, not an HTTP request.
use super::*;
use crate::server::unique_json::UniqueJson;

fn invalid() -> ApiError {
    conflict(
        "local_writer_transfer_invalid",
        "the private transfer decision must match the original create and reviewed loss report",
    )
}

#[derive(Clone, Copy)]
pub(in crate::server::tenant_provisioning) enum DecisionKind {
    Publication,
    Transfer,
    Configuration,
    Capacity,
    Trial,
    Measured,
    Deployment,
    Pending,
}

pub(in crate::server::tenant_provisioning) struct DecisionFile {
    // Pin the inode until the last check so unlink/recreate cannot reuse it.
    file: File,
    kind: DecisionKind,
    pub(in crate::server::tenant_provisioning) digest: String,
}

impl DecisionKind {
    fn limit(self) -> u64 {
        match self {
            Self::Capacity => 64 * 1024, // Includes the escaped S8 record.
            Self::Measured => 128 * 1024,
            _ => 4096,
        }
    }

    pub(in crate::server::tenant_provisioning) fn invalid(self) -> ApiError {
        match self {
            Self::Transfer => invalid(),
            Self::Publication => conflict(
                "local_writer_publication_invalid",
                "the private publication approval must match the original paired create",
            ),
            Self::Configuration => conflict(
                "local_writer_configuration_invalid",
                "the private writer configuration must match the original create and local decisions",
            ),
            Self::Capacity => conflict(
                "local_writer_capacity_invalid",
                "the private capacity request must match the approved writer configuration",
            ),
            Self::Trial | Self::Measured => conflict(
                "local_writer_measurement_unverified",
                "retain the trial and measurement for reconciliation; do not retry the exercise",
            ),
            Self::Deployment => conflict(
                "local_writer_deployment_invalid",
                "the private deployment decision must match the measured writer projection",
            ),
            Self::Pending => conflict(
                "local_writer_pending_invalid",
                "the private pending decision must match the approved controller configuration",
            ),
        }
    }

    fn path(self, directory: &Directory, op: &str) -> Result<PathBuf, ApiError> {
        if !is_hex(op, 32) {
            return Err(self.invalid());
        }
        let kind = match self {
            Self::Publication => "publication",
            Self::Transfer => "transfer",
            Self::Configuration => "configuration",
            Self::Capacity => "capacity",
            Self::Trial => "trial",
            Self::Measured => "measured",
            Self::Deployment => "deployment",
            Self::Pending => "pending",
        };
        Ok(directory.path.join(format!("tenant-{kind}-{op}.json")))
    }

    pub(in crate::server::tenant_provisioning) fn absent(
        self,
        directory: &Directory,
        op: &str,
    ) -> Result<bool, ApiError> {
        match std::fs::symlink_metadata(self.path(directory, op)?) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(_) => Err(self.invalid()),
        }
    }

    pub(in crate::server::tenant_provisioning) fn read(
        self,
        directory: &Directory,
        op: &str,
    ) -> Result<Option<(DecisionFile, Value)>, ApiError> {
        let invalid = || self.invalid();
        let path = self.path(directory, op)?;
        let file = match open_unfollowed(&path, false) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(invalid()),
        };
        let meta = file.metadata().map_err(|_| invalid())?;
        let info = facts(&file).map_err(|_| invalid())?;
        if !meta.is_file()
            || meta.len() > self.limit()
            || info.links != 1
            || info.private != Some(true)
        {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        (&file)
            .take(self.limit() + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        if bytes.len() as u64 != meta.len() {
            return Err(invalid());
        }
        let UniqueJson(document) = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        Ok(Some((
            DecisionFile {
                file,
                kind: self,
                digest: sha256_hex(&bytes),
            },
            document,
        )))
    }
}

/// Spend the attempt before taking an archive pin. An empty or incomplete
/// receipt after interruption requires reconciliation, not another download.
pub(super) struct Trial(File);

impl Trial {
    pub(super) fn check_work(directory: &Directory, work: &Path) -> Result<(), ApiError> {
        let invalid = || DecisionKind::Capacity.invalid();
        let admin = directory.path.canonicalize().map_err(|_| refused())?;
        if !work.is_absolute()
            || work.canonicalize().map_err(|_| invalid())? != work
            || work.starts_with(admin)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn begin(directory: &Directory, op: &str) -> Result<Self, ApiError> {
        let kind = DecisionKind::Trial;
        if !DecisionKind::Measured.absent(directory, op)? {
            return Err(kind.invalid());
        }
        let file = cloud_backup::create_private_file(&kind.path(directory, op)?)
            .map_err(|_| kind.invalid())?;
        file.sync_all()
            .and_then(|_| directory.handle.sync_all())
            .map_err(|_| kind.invalid())?;
        Ok(Self(file))
    }

    pub(super) fn publish(
        mut self,
        directory: &Directory,
        op: &str,
        report: &Value,
        confirm: impl Fn() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let kind = DecisionKind::Measured;
        let invalid = || kind.invalid();
        let bytes = serde_json::to_vec(report).map_err(internal)?;
        if bytes.len() as u64 > kind.limit() {
            return Err(invalid());
        }
        let digest = sha256_hex(&bytes);
        let mut temp = tempfile::NamedTempFile::new_in(&directory.path).map_err(|_| invalid())?;
        temp.write_all(&bytes)
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|_| invalid())?;
        self.0
            .write_all(json!(digest).to_string().as_bytes())
            .and_then(|_| self.0.sync_all())
            .map_err(|_| invalid())?;
        let (trial, saved) = DecisionKind::Trial
            .read(directory, op)?
            .ok_or_else(invalid)?;
        if saved != digest
            || facts(&self.0).map_err(|_| invalid())?.id
                != facts(&trial.file).map_err(|_| invalid())?.id
        {
            return Err(invalid());
        }
        confirm()?;
        trial.confirm(directory, op)?;
        temp.persist_noclobber(kind.path(directory, op)?)
            .map_err(|_| invalid())?;
        directory.handle.sync_all().map_err(|_| invalid())?;
        let (file, _) = kind.read(directory, op)?.ok_or_else(invalid)?;
        if file.digest != digest {
            return Err(invalid());
        }
        Ok(())
    }
}

impl DecisionFile {
    pub(super) fn confirm(&self, directory: &Directory, op: &str) -> Result<(), ApiError> {
        let invalid = || self.kind.invalid();
        let (current, _) = self.kind.read(directory, op)?.ok_or_else(invalid)?;
        let original = facts(&self.file).map_err(|_| invalid())?;
        if original.links != 1
            || original.private != Some(true)
            || original.id != facts(&current.file).map_err(|_| invalid())?.id
            || current.digest != self.digest
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(in crate::server::tenant_provisioning) struct LocalTransfer {
    pub(in crate::server::tenant_provisioning) file: DecisionFile,
    document: Value,
    pub(in crate::server::tenant_provisioning) acknowledgement: TransferAcknowledgement,
}

impl LocalTransfer {
    pub(in crate::server::tenant_provisioning) fn read(
        directory: &Directory,
        op: &str,
    ) -> Result<Option<Self>, ApiError> {
        let Some((file, document)) = DecisionKind::Transfer.read(directory, op)? else {
            return Ok(None);
        };
        let acknowledgement: TransferAcknowledgement =
            serde_json::from_value(document["acknowledgement"].clone()).map_err(|_| invalid())?;
        if !is_hex(&acknowledgement.report_id, 64)
            || acknowledgement.expected_epoch != DecimalU64::from(1)
            || !is_hex(&acknowledgement.expected_revision, 32)
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            file,
            document,
            acknowledgement,
        }))
    }

    pub(in crate::server::tenant_provisioning) fn check(
        &self,
        intent: &Intent,
    ) -> Result<(), ApiError> {
        if self.document
            != json!({
                "schema": "vlite.local-writer-transfer/1",
                "operation_id": intent.operation_id,
                "tenant_id": intent.tenant_id,
                "principal": intent.principal,
                "request_digest": intent.request_digest,
                "accept_unknown_loss": true,
                "acknowledgement": self.acknowledgement,
            })
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn confirm(&self, directory: &Directory, intent: &Intent) -> Result<(), ApiError> {
        self.check(intent)?;
        self.file.confirm(directory, &intent.operation_id)
    }
}
