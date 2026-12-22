//! The automatic per-tenant reader startup token, projected as a token file
//! or the legacy `VLITE_AUTH_TOKEN` environment secret on create.
//! One random 256-bit token per tenant, created once inside the pinned
//! private admin directory and committed by its SHA-256 in a create-only
//! record beside the operation records. The record never holds the value.
//! A lost, replaced or tampered token refuses; it is never regenerated
//! under the recorded commitment, so every reader of a tenant shares the one
//! token its control plane can present.
use super::*;
use crate::server::tenant_provisioning::{archive_target, arm::ReaderRequest, reader_inputs};

pub(in super::super::super) struct ReaderCredentials {
    pub(in super::super::super) token: ReaderToken,
    pub(in super::super::super) database: Option<Original>,
}

impl Original {
    /// Only the ARM adapter calls this, directly into its wiping staged set.
    pub(in super::super::super) fn reader_projection(self) -> String {
        let mut bytes = self.encoded();
        let projected = std::str::from_utf8(&bytes).expect("hex digits").to_owned();
        crate::crypto::wipe(&mut bytes);
        projected
    }
}

fn refused() -> ApiError {
    conflict(
        "reader_token_custody_unproven",
        "the tenant's reader token and its private admin custody cannot be verified; no replacement is generated",
    )
}

/// A tenant's reader token (64 lowercase hex), wiped on drop.
pub(in super::super::super) struct ReaderToken(String);

impl ReaderToken {
    pub(in super::super::super) fn expose(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(in super::super::super) fn for_test(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl Drop for ReaderToken {
    fn drop(&mut self) {
        // SAFETY: wiping with zeros keeps the string valid UTF-8.
        crate::crypto::wipe(unsafe { self.0.as_bytes_mut() });
    }
}

impl std::fmt::Debug for ReaderToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReaderToken(..)")
    }
}

impl Directory {
    pub(in super::super::super) fn reader_credentials(
        &self,
        ops: &Operations,
        objects: &Objects,
        request: ReaderRequest<'_>,
    ) -> Result<ReaderCredentials, ApiError> {
        let database = match request.key_ref {
            None => None,
            Some(reference) => {
                // Re-resolve the exact approved launch independently of the adapter
                // before opening the private original. Never mint a replacement.
                let loaded = ops.load(request.operation)?;
                let intent = &loaded.intent;
                let stored = archive_target::for_reader(ops, intent)?;
                let (snapshot, _) = objects.read()?;
                let resolved = reader_inputs::resolve_credentials(
                    reader_inputs::classify(&snapshot, request.tenant),
                    &loaded,
                    &stored,
                    snapshot
                        .record_for(request.tenant)
                        .map(|route| route.binding_generation),
                    request.enrollment,
                )?;
                if intent.tenant_id != request.tenant
                    || resolved.reader.resource != request.app
                    || resolved.key_secret_ref.as_deref() != Some(reference)
                    || resolved.profile.bodies().get(request.app) != Some(request.body)
                    || resolved.secrets != request.files
                {
                    return Err(delivery::provenance_unproven());
                }
                let plan = aca::reader_apps(ops, objects, intent, Some(&resolved.endpoint))?;
                let installed = plan.installed.ok_or_else(delivery::install_unproven)?;
                if installed.create != stored.create_operation
                    || plan.writers != stored.writer_apps
                    || !plan.readers.is_empty()
                {
                    return Err(delivery::install_unproven());
                }
                let (create, profile, _) =
                    archive_target::linked_writer(ops, &stored.deployment_id)?;
                if create.intent.operation_id != installed.create
                    || create.intent.tenant_id != request.tenant
                    || create.intent.request_digest != stored.create_request_digest
                {
                    return Err(delivery::provenance_unproven());
                }
                storage::verify(ops, &profile, &create.intent)?;
                runtime::verify_reader_trust(ops, &create.intent, &resolved.files)?;
                installed.admit_reader(
                    request
                        .enrollment
                        .map(|proof| (proof, resolved.capacity_bytes)),
                    request.body,
                )?;
                let original = self.original(ops, &create, &profile, None)?;
                if original.writer_binding()["projected_sha256"] != installed.projected_sha256 {
                    return Err(delivery::provenance_unproven());
                }
                Some(original)
            }
        };
        Ok(ReaderCredentials {
            token: self.reader_token(ops, request.tenant)?,
            database,
        })
    }

    /// The tenant's reader token, created on first use and reread after.
    pub(in super::super::super) fn reader_token(
        &self,
        ops: &Operations,
        tenant: &str,
    ) -> Result<ReaderToken, ApiError> {
        if !is_hex(tenant, 32) {
            return Err(refused());
        }
        let binding = json!({
            "schema": "vlite.reader-token/1",
            "tenant_id": tenant,
        });
        let tag = Sha256::digest(serde_json::to_vec(&binding).map_err(|_| refused())?);
        let record = format!("{}/reader-tokens/{tenant}.json", ops.prefix);
        let path = self.path.join(format!("tenant-reader-token-{tenant}.key"));
        let file = match open_unfollowed(&path, false) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A recorded token that is gone is lost, not replaceable.
                if ops.get(&record)?.is_some() {
                    return Err(refused());
                }
                let mut bytes = Bytes([0; 32]);
                getrandom::fill(&mut bytes.0).map_err(|_| refused())?;
                let mut file = crate::server::cloud_backup::create_private_file(&path)
                    .map_err(|_| refused())?;
                file.write_all(&tag)
                    .and_then(|_| file.write_all(&bytes.0))
                    .and_then(|_| file.sync_all())
                    .and_then(|_| self.handle.sync_all())
                    .map_err(|_| refused())?;
                drop(file);
                open_unfollowed(&path, false).map_err(|_| refused())?
            }
            Err(_) => return Err(refused()),
        };
        let mut file = file;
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
        let token = ReaderToken(hex(&bytes.0));
        let mut expected = binding;
        expected["token_sha256"] = json!(sha256_hex(token.expose().as_bytes()));
        let expected = serde_json::to_vec(&expected).map_err(|_| refused())?;
        // A crash after the token but before its record completes here.
        if !ops.create(&record, &expected)? && ops.get(&record)?.ok_or_else(refused)?.0 != expected
        {
            return Err(refused());
        }
        Ok(token)
    }
}
