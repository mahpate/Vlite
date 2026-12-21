//! The automatic per-tenant validator signer: one Ed25519 key per tenant,
//! `validator-<tenant>`, created once inside the pinned private admin
//! directory and committed by its public key in a create-only record
//! beside the operation records. A lost, replaced or tampered key refuses;
//! it is never regenerated under the recorded identity. Its public key
//! is projected beside the operator's gateway key for generated installers.
//! The writer must actually load that two-key bundle to admit it.
use super::*;
use crate::server::principal_envelope;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The readiness envelope lifetime of an automatic signer.
const LIFETIME_MS: u64 = 60_000;

fn refused() -> ApiError {
    conflict(
        "validator_signer_custody_unproven",
        "the tenant's validator key and its private admin custody cannot be verified; no replacement is generated",
    )
}

/// The automatic signer and the public bundle entry the writer must trust.
pub(in super::super::super) struct Automatic {
    pub(in super::super::super) signer: ValidatorSigner,
    pub(in super::super::super) public: Value,
}

impl Directory {
    /// The tenant's validator signer, created on first use and reread after.
    pub(in super::super::super) fn validator(
        &self,
        ops: &Operations,
        tenant: &str,
    ) -> Result<Automatic, ApiError> {
        self.load_validator(ops, tenant, true)
    }

    /// Observation cannot create a key or finish an interrupted commitment.
    pub(in super::super::super) fn recorded_validator(
        &self,
        ops: &Operations,
        tenant: &str,
    ) -> Result<Automatic, ApiError> {
        self.load_validator(ops, tenant, false)
    }

    fn load_validator(
        &self,
        ops: &Operations,
        tenant: &str,
        provision: bool,
    ) -> Result<Automatic, ApiError> {
        if !is_hex(tenant, 32) {
            return Err(refused());
        }
        let kid = ValidatorSigner::kid_for(tenant);
        let binding = json!({
            "schema": "vlite.validator-signer/1",
            "tenant_id": tenant,
            "kid": kid,
        });
        let tag = Sha256::digest(serde_json::to_vec(&binding).map_err(|_| refused())?);
        let record_for = |public: &str| {
            let mut record = binding.clone();
            record["public_key"] = json!(public);
            serde_json::to_vec(&record).map_err(|_| refused())
        };
        let record = format!("{}/validators/{tenant}.json", ops.prefix);
        let path = self.path.join(format!("tenant-validator-{tenant}.key"));
        let file = match open_unfollowed(&path, false) {
            Ok(file) => file,
            Err(e) if provision && e.kind() == std::io::ErrorKind::NotFound => {
                // A recorded key that is gone is lost, not replaceable.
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
        let pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(&bytes.0)
            .map_err(|_| refused())?;
        let public = URL_SAFE_NO_PAD.encode(ring::signature::KeyPair::public_key(&pair).as_ref());
        let expected = record_for(&public)?;
        // A crash after the key but before its record completes here.
        if !(provision && ops.create(&record, &expected)?)
            && ops.get(&record)?.ok_or_else(refused)?.0 != expected
        {
            return Err(refused());
        }
        let entry = json!({"kid": kid, "public_key": public});
        let bundle = serde_json::to_vec(&json!({
            "schema_version": 1,
            "delivery_generation": 1,
            "keys": [entry],
        }))
        .map_err(|_| refused())?;
        let signer = principal_envelope::Signer::from_gateway_bundle(
            principal_envelope::GatewayKeyBundle::new(&bundle, &kid, Some(&bytes.0[..])),
        )
        .map_err(|_| refused())?;
        Ok(Automatic {
            signer: ValidatorSigner {
                signer,
                lifetime_ms: LIFETIME_MS,
                required: false,
            },
            public: entry,
        })
    }
}
