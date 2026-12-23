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

pub(in crate::server::tenant_provisioning) struct LocalTransfer {
    // Pin the inode until the last check so unlink/recreate cannot reuse it.
    file: File,
    pub(in crate::server::tenant_provisioning) digest: String,
    document: Value,
    pub(super) acknowledgement: TransferAcknowledgement,
}

impl LocalTransfer {
    fn path(directory: &Directory, op: &str) -> Result<PathBuf, ApiError> {
        if !is_hex(op, 32) {
            return Err(invalid());
        }
        Ok(directory.path.join(format!("tenant-transfer-{op}.json")))
    }

    pub(in crate::server::tenant_provisioning) fn absent(
        directory: &Directory,
        op: &str,
    ) -> Result<bool, ApiError> {
        match std::fs::symlink_metadata(Self::path(directory, op)?) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(_) => Err(invalid()),
        }
    }

    pub(in crate::server::tenant_provisioning) fn read(
        directory: &Directory,
        op: &str,
    ) -> Result<Option<Self>, ApiError> {
        let path = Self::path(directory, op)?;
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
            digest: sha256_hex(&bytes),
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
        let current = Self::read(directory, &intent.operation_id)?.ok_or_else(invalid)?;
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
