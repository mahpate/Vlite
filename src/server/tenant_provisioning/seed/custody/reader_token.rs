//! The automatic per-tenant reader token: the `VLITE_AUTH_TOKEN` value a
//! tenant's reader apps receive as their referenced ACA secret on create.
//! One random 256-bit token per tenant, created once inside the pinned
//! private admin directory and committed by its SHA-256 in a create-only
//! record beside the operation records. The record never holds the value.
//! A lost, replaced or tampered token refuses; it is never regenerated
//! under the recorded commitment, so every reader of a tenant shares the one
//! token its control plane can present.
use super::*;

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
