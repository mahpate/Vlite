//! An operator decision in the locked directory, not an HTTP request.
use super::*;
use crate::server::unique_json::UniqueJson;

const LIMIT: u64 = 4096;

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
    Pending,
}

pub(in crate::server::tenant_provisioning) struct DecisionFile {
    // Pin the inode until the last check so unlink/recreate cannot reuse it.
    file: File,
    kind: DecisionKind,
    pub(in crate::server::tenant_provisioning) digest: String,
}

impl DecisionKind {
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
        if !meta.is_file() || meta.len() > LIMIT || info.links != 1 || info.private != Some(true) {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        (&file)
            .take(LIMIT + 1)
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
