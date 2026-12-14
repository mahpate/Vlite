//! Sanitized recovery bundle captured with each cloud backup set
//! (feature-backup-ha ITEM-003/004).
//!
//! The bundle is the typed recovery configuration: tenants, dashboard account
//! identities and roles, the scoped-credential inventory, and the names of the
//! secrets a restore target must provision. It never holds a secret value, a
//! password or credential hash, a session, a filesystem path or host identity.
//! Import is rekey-only: accounts arrive disabled with unusable passwords,
//! credentials are reported for re-issue (the restored lineage rejects the old
//! ones) and webhook subscriptions are reported for re-creation.
//!
//! Every configuration is certified as one cross-store whole (unique
//! identities, every tenant reference resolves) at capture, parse and import.
//! The bundle names the installation, source lineage, database object digest
//! and admitted policy it was captured with, and a restore refuses a bundle
//! whose values differ from its set's manifest. This is a hash binding, not an
//! authenticated capture: a self-consistent rewrite by a writer to the trusted
//! containers is outside the hash chain's guarantee (see docs/SECURITY.md).
use super::*;
use crate::memory::binding::{BindingSet, BindingState};
use serde::Serialize;
use std::{collections::HashSet, path::Path as FilePath};

pub(super) const SCHEMA: &str = "vlite.recovery-bundle/1";
/// A bundle that carries the memory binding set in force at capture.
/// Servers that predate it reject it, so they never restore memory without
/// its bindings.
pub(super) const SCHEMA_V2: &str = "vlite.recovery-bundle/2";
pub(super) const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 1024;

/// State that is never captured; a restore provisions or re-issues it.
pub(super) const EXCLUDED: [&str; 10] = [
    "sessions",
    "password_hashes",
    "credential_secret_hashes",
    "webhook_urls_and_signing_secrets",
    "bearer_tokens",
    "tls_material",
    "audit_log",
    "provider_configuration",
    "filesystem_paths",
    "host_identity",
];

/// Profile refusals: database shapes a cloud backup set cannot yet carry
/// with a complete verify/drill/restore path. Returned as `(code, message)`.
/// Served memory is carried in a `/2` bundle (section 14.5), not refused.
/// An encrypted database is carried only under HA writer authority (`ha`),
/// whose encrypted manifest profile, keyed drill and replicas share the
/// server's existing key custody.
pub(super) fn refusal(encrypted: bool, ha: bool) -> Option<(&'static str, &'static str)> {
    (encrypted && !ha).then_some((
        "encrypted_cloud_backup_unqualified",
        "cloud backup of an encrypted database is supported only for an HA writer (encrypted HA manifest profile with a keyed drill); a standalone server and every restore remain refused",
    ))
}

/// One secret the restore target must provision. Only the name and whether
/// the source had it configured are recorded, never the value or its path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SecretReference {
    pub name: String,
    pub configured: bool,
    pub action: String,
}

/// The captured configuration; compared before and after the database copy.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub tenants: Vec<super::tenants::Tenant>,
    pub accounts: Vec<super::users::RecoveryAccount>,
    /// Credential identities and grants (no secret hash); reported for
    /// re-issue, never restored.
    pub credentials: Vec<super::credentials::RecoveryCredential>,
    pub webhook_subscriptions: usize,
    pub secret_references: Vec<SecretReference>,
    pub excluded: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bundle {
    pub schema: String,
    pub created_unix_ms: u64,
    pub installation_id: String,
    /// Hex lineage of the captured database, if it has one.
    pub source_lineage: Option<String>,
    /// SHA-256 of the database object captured with this configuration.
    pub database_sha256: String,
    /// The admitted policy the set was captured under; equals the manifest's.
    pub policy: super::cloud_backup::PolicyCapture,
    /// Always true: the restore re-keys every credential and account.
    pub rekey_only: bool,
    pub config: Config,
    /// The `memory-bindings-v1` set served at capture; present exactly in a
    /// `/2` bundle. Its principals are credential IDs that the restore does
    /// not bring back, so it grants nothing until the operator re-keys it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bindings: Option<Value>,
}

fn reference(name: &str, configured: bool, action: &str) -> SecretReference {
    SecretReference {
        name: name.into(),
        configured,
        action: action.into(),
    }
}

/// Names the server writes into the admin directory. Anything else may be
/// security state this bundle does not carry, so capture refuses rather than
/// silently leaving it behind. `lost+found` is a filesystem artifact.
fn recognized(name: &str, directory: bool) -> bool {
    if directory {
        return matches!(name, "cloud-backup" | "compaction" | "lost+found");
    }
    let generated = |name: &str| {
        let name = name.strip_suffix(".manifest.json").unwrap_or(name);
        admin::generated(name, "backup-") || admin::generated(name, "restore-")
    };
    // An interrupted atomic write: the temporary-file helper's default name,
    // ".tmp" and six random ASCII alphanumerics.
    let temporary = |name: &str| {
        name.strip_prefix(".tmp")
            .is_some_and(|r| r.len() == 6 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
    };
    matches!(
        name,
        "users.json"
            | "tenants.json"
            | "credentials.json"
            | "webhooks.json"
            | "webhooks.json.tmp"
            | "webhooks.cursor"
            | "webhooks.cursor.tmp"
            | "audit.jsonl"
            | "audit.1.jsonl"
            | "next-startup"
            | "control-state.lock"
            // Fingerprints of revoked bearer tokens. Bearer tokens are
            // excluded from the bundle (a restore provisions new ones), so
            // the marker stays with this installation's admin directory,
            // which in-place maintenance and failover keep byte-identical.
            | admin::TOKEN_REVOCATIONS
    ) || temporary(name)
        || generated(name)
        || name
            .strip_prefix("disk-ann-")
            .and_then(|n| n.strip_suffix(".dann"))
            .is_some_and(|n| n.parse::<u16>().is_ok())
}

/// Pure migration-side counterpart of the admin-directory inventory check.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn migration_sidecar_known(name: &str, directory: bool, symlink: bool) -> bool {
    !symlink && recognized(name, directory)
}

/// Refuses an admin directory with an entry the server did not write. Only
/// the count is reported; symbolic links are never recognized.
fn check_directory(directory: &FilePath) -> Result<(), ApiError> {
    let mut unknown = 0usize;
    for entry in std::fs::read_dir(directory).map_err(internal)? {
        let entry = entry.map_err(internal)?;
        let kind = entry.file_type().map_err(internal)?;
        let known = (kind.is_file() || kind.is_dir())
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| recognized(name, kind.is_dir()));
        unknown += usize::from(!known);
    }
    if unknown == 0 {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "recovery_config_unrecognized",
            format!(
                "the admin directory holds {unknown} entries the server did not write; move them out so no security state is left out of the backup"
            ),
        ))
    }
}

/// Cross-store certification: every entry is well-formed, identities are
/// unique, and every account and credential tenant resolves within the same
/// configuration (deleted tenants stay as tombstones, so they resolve).
/// Messages never echo a value.
pub(super) fn certify(c: &Config) -> Result<(), &'static str> {
    if c.tenants.len() > MAX_ENTRIES
        || c.accounts.len() > MAX_ENTRIES
        || c.credentials.len() > 64 * MAX_ENTRIES
        || c.secret_references.len() > 64
    {
        return Err("the recovery configuration has too many entries");
    }
    if !super::tenants::valid_store(&c.tenants) {
        return Err("a tenant entry is invalid or duplicated");
    }
    let tenants: HashSet<&str> = c.tenants.iter().map(|t| t.id.as_str()).collect();
    let resolves = |t: &Option<String>| t.as_deref().is_none_or(|id| tenants.contains(id));
    let mut usernames = HashSet::new();
    for account in &c.accounts {
        if account.check().is_err() || !usernames.insert(account.username.as_str()) {
            return Err("an account entry is invalid or duplicated");
        }
        if !resolves(&account.tenant_id) {
            return Err("an account names a tenant the configuration does not hold");
        }
    }
    let mut ids = HashSet::new();
    for credential in &c.credentials {
        credential.check()?;
        if !ids.insert(credential.id.as_str()) {
            return Err("a credential ID is duplicated");
        }
        if !resolves(&credential.tenant_id) {
            return Err("a credential names a tenant the configuration does not hold");
        }
    }
    let mut names = HashSet::new();
    for r in &c.secret_references {
        let valid = (1..=64).contains(&r.name.len())
            && r.name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            && r.action.len() <= 256
            && !r.action.chars().any(char::is_control);
        if !valid || !names.insert(r.name.as_str()) {
            return Err("a secret reference is invalid or duplicated");
        }
    }
    if c.excluded.iter().map(String::as_str).ne(EXCLUDED) {
        return Err("the recovery configuration has an unexpected exclusion list");
    }
    Ok(())
}

fn inconsistent(message: &'static str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "recovery_config_inconsistent",
        format!("the live recovery configuration is inconsistent: {message}"),
    )
}

/// Reads the live admin stores. `now` fixes credential states so two
/// captures of unchanged stores compare equal. The result is certified.
pub(super) fn capture(
    admin: &admin::AdminState,
    webhooks: &webhooks::Dispatcher,
    now: u64,
) -> Result<Config, ApiError> {
    if let Some(directory) = &admin.directory {
        check_directory(directory)?;
    }
    let tenants = match &admin.tenants {
        Some(store) => super::tenants::recovery_inventory(store)?,
        None => Vec::new(),
    };
    let accounts = match &admin.users {
        Some(users) => users.recovery_inventory()?,
        None => Vec::new(),
    };
    let credentials = match &admin.credentials {
        Some(store) => store.recovery_inventory(now)?,
        None => Vec::new(),
    };
    let webhook_subscriptions = webhooks.subscription_count()?;
    let (admin_token, read_only_token) = {
        let auth = admin.auth.lock().map_err(internal)?;
        (auth.admin.is_some(), auth.read_only.is_some())
    };
    let secret_references = vec![
        reference(
            "admin_token",
            admin_token,
            "provision a new administration token on the restore target",
        ),
        reference(
            "read_only_token",
            read_only_token,
            "provision a new read-only token if it is still required",
        ),
        reference(
            "dashboard_passwords",
            !accounts.is_empty(),
            "sign in with the fresh restore admin, then reset and enable each account",
        ),
        reference(
            "scoped_credentials",
            !credentials.is_empty(),
            "issue new credentials; the restored database lineage rejects the old ones",
        ),
        reference(
            "webhook_signing_secrets",
            webhook_subscriptions > 0,
            "recreate webhook subscriptions with new signing secrets",
        ),
    ];
    let config = Config {
        tenants,
        accounts,
        credentials,
        webhook_subscriptions,
        secret_references,
        excluded: EXCLUDED.iter().map(|s| (*s).to_owned()).collect(),
    };
    certify(&config).map_err(inconsistent)?;
    Ok(config)
}

/// The database copy and the configuration must describe the same moment:
/// a change between the two captures fails the set instead of mixing them.
/// Equal reads bracket the copy; they do not serialize it with admin writes,
/// so a change made and reverted between the two reads goes unseen. Import
/// is rekey-only, so such a configuration still cannot grant access.
pub(super) fn stable(before: &Config, after: &Config) -> Result<(), ApiError> {
    let a = serde_json::to_vec(before).map_err(internal)?;
    let b = serde_json::to_vec(after).map_err(internal)?;
    if a == b {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "recovery_config_unstable",
            "the recovery configuration changed while the backup was captured; retry",
        ))
    }
}

pub(super) fn bundle(
    config: Config,
    installation_id: &str,
    lineage: Option<u64>,
    database_sha256: &str,
    policy: super::cloud_backup::PolicyCapture,
    memory: Option<&BindingSet>,
    now: u64,
) -> Bundle {
    Bundle {
        schema: if memory.is_some() { SCHEMA_V2 } else { SCHEMA }.into(),
        created_unix_ms: now,
        installation_id: installation_id.into(),
        source_lineage: lineage.map(|l| format!("{l:016x}")),
        database_sha256: database_sha256.into(),
        policy,
        rekey_only: true,
        config,
        memory_bindings: memory.map(crate::memory::binding::to_json),
    }
}

/// The binding set a `/2` bundle carries, validated as a bindings file is.
pub(super) fn memory_set(bundle: &Bundle) -> Result<Option<BindingSet>, &'static str> {
    const INVALID: &str = "the recovery bundle memory bindings are invalid";
    let Some(value) = &bundle.memory_bindings else {
        return Ok(None);
    };
    let bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
    let set = crate::memory::binding::parse(&bytes).map_err(|_| INVALID)?;
    if set.bindings.is_empty() {
        return Err(INVALID);
    }
    Ok(Some(set))
}

/// Counts only: the summary never names a binding, principal or scope.
pub(super) fn memory_summary(set: &BindingSet) -> Value {
    let active = set
        .bindings
        .iter()
        .filter(|b| b.state == BindingState::Active)
        .count();
    let principals: HashSet<&str> = set
        .bindings
        .iter()
        .flat_map(|b| b.grants.iter().map(|g| g.principal.as_str()))
        .collect();
    json!({"bindings":set.bindings.len(),"active":active,
        "retired":set.bindings.len() - active,"principals_to_rekey":principals.len()})
}

/// One active binding `b1` on graph `g1` and one retired binding `b0` on
/// graph `g0`, both of `@root` with no evidence collection and granting the
/// same principal.
#[cfg(test)]
pub(super) fn memory_bindings() -> BindingSet {
    let mut entry = json!({"binding":"b1","tenant":"@root","generation":1,
        "state":"active","graph":"g1","evidence_collection":null,
        "schema_version":crate::memory::binding::SCHEMA_VERSION,
        "ranking_version":crate::memory::binding::RANKING_VERSION,
        "digest_version":crate::memory::binding::DIGEST_VERSION,
        "receipt_window_ms":60000,
        "grants":[{"principal":"abcdefgh2345","scopes":[{"agent":"a"}],
            "read_scopes":[],"raw_access":false}]});
    let mut retired = entry.clone();
    retired["binding"] = json!("b0");
    retired["graph"] = json!("g0");
    retired["state"] = json!("retired");
    retired["retired_at_ms"] = json!(5);
    entry["generation"] = json!(2);
    let document = json!({"version":crate::memory::binding::VERSION,
        "bindings":[retired, entry]});
    crate::memory::binding::parse(&serde_json::to_vec(&document).unwrap()).unwrap()
}

/// Parses, validates and certifies a downloaded bundle. Errors are fixed
/// text: no parser diagnostic or bundle value is echoed.
pub(super) fn parse(bytes: &[u8]) -> Result<Bundle, &'static str> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("the recovery bundle is too large");
    }
    let bundle: Bundle =
        serde_json::from_slice(bytes).map_err(|_| "the recovery bundle is invalid")?;
    match (bundle.schema.as_str(), bundle.memory_bindings.is_some()) {
        (SCHEMA, false) | (SCHEMA_V2, true) => {}
        (SCHEMA, true) | (SCHEMA_V2, false) => {
            return Err("the recovery bundle memory section does not match its schema");
        }
        _ => return Err("the recovery bundle schema is unsupported"),
    }
    memory_set(&bundle)?;
    if !bundle.rekey_only {
        return Err("the recovery bundle is not rekey-only");
    }
    let sha = &bundle.database_sha256;
    if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("the recovery bundle names no valid database object");
    }
    if bundle.policy.check().is_err() {
        return Err("the recovery bundle policy capture is invalid");
    }
    certify(&bundle.config)?;
    Ok(bundle)
}

/// Rekey-only import into a new, empty admin directory: refuses a directory
/// with any entry at all, writes the accounts (all disabled, unusable
/// passwords, plus the required fresh super admin) and the tenants, re-reads
/// both stores as a server start would, and returns the operator report.
/// Credentials and webhooks are never written.
///
/// `directory` must have no other writer: a failure removes the stores this
/// import persisted by path, so a store another writer swapped in between
/// would be removed with them. The restore passes a subdirectory of its
/// owner-only staging directory.
pub(super) fn import(
    bundle: &Bundle,
    directory: &FilePath,
    fresh_admin: (&str, &str),
) -> std::io::Result<Value> {
    certify(&bundle.config).map_err(std::io::Error::other)?;
    let meta = std::fs::symlink_metadata(directory)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(std::io::Error::other(
            "the restore admin directory must be a real directory",
        ));
    }
    if std::fs::read_dir(directory)?.next().is_some() {
        return Err(std::io::Error::other(
            "the restore admin directory is not empty; use a new, empty directory",
        ));
    }
    let c = &bundle.config;
    // Any step can fail after a store is in place (a directory sync fails
    // after its file is persisted), so cleanup covers every step, but it
    // removes only the files this import persisted: a store another writer
    // created first (a failed no-clobber persist) is never touched.
    let mut created = Vec::new();
    let written = (|| {
        let accounts =
            super::users::rekey_import(directory, &c.accounts, fresh_admin, &mut created)?;
        super::tenants::recovery_import(directory, &c.tenants, &mut created)?;
        super::users::verify_rekeyed(directory, fresh_admin)?;
        Ok(accounts)
    })();
    let accounts = match written {
        Ok(accounts) => accounts,
        Err(error) => {
            for path in &created {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
    };
    Ok(json!({
        "schema": bundle.schema,
        "rekey_only": true,
        "source_lineage": bundle.source_lineage,
        "tenants": c.tenants.len(),
        "accounts_imported_disabled": c.accounts.len(),
        "accounts_written": accounts,
        "fresh_admin": fresh_admin.0.trim().to_ascii_lowercase(),
        "credentials_to_reissue": c.credentials,
        "webhook_subscriptions_to_recreate": c.webhook_subscriptions,
        "secret_references": c.secret_references,
        "excluded": c.excluded,
        "memory_bindings": bundle.memory_bindings.as_ref()
            .and_then(|m| m["bindings"].as_array().map(Vec::len)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Config {
        let tenants: Vec<super::super::tenants::Tenant> = serde_json::from_value(json!([
            {"id": "c".repeat(32), "name": "Contoso", "max_vectors": 10}
        ]))
        .unwrap();
        let accounts: Vec<super::super::users::RecoveryAccount> = serde_json::from_value(json!([
            {"username":"ops","role":"super_admin","disabled":false},
            {"username":"reader","role":"viewer","tenant_id":"c".repeat(32),"disabled":true}
        ]))
        .unwrap();
        Config {
            tenants,
            accounts,
            credentials: serde_json::from_value(json!([{
                "id":"abcdefghijkl","name":"ci","tenant_id":null,"collections":["*"],
                "operations":["read"],"state":"active","expires_unix_ms":99
            }]))
            .unwrap(),
            webhook_subscriptions: 2,
            secret_references: vec![reference("admin_token", true, "provision")],
            excluded: EXCLUDED.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    const DB_SHA: &str = "5c";

    fn sealed(config: Config, lineage: Option<u64>) -> Bundle {
        let policy = super::super::cloud_backup::fake::policy_capture();
        bundle(config, "id", lineage, &DB_SHA.repeat(32), policy, None, 1)
    }

    fn sealed_with_memory() -> Bundle {
        let policy = super::super::cloud_backup::fake::policy_capture();
        let set = memory_bindings();
        bundle(
            sample(),
            "id",
            None,
            &DB_SHA.repeat(32),
            policy,
            Some(&set),
            1,
        )
    }

    fn reparse(value: &Value) -> Result<Bundle, &'static str> {
        parse(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn bundle_round_trips_without_secret_material() {
        let b = sealed(sample(), Some(0xfeed));
        let bytes = serde_json::to_vec(&b).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        for forbidden in [
            "$argon2",
            "secret_sha256",
            "\"password\"",
            "\"url\"",
            "\"token\"",
        ] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
        let parsed = parse(&bytes).unwrap();
        assert_eq!(parsed.source_lineage.as_deref(), Some("000000000000feed"));
        assert!(parsed.rekey_only);
        assert_eq!(parsed.config.accounts.len(), 2);
        assert_eq!(parsed.database_sha256, DB_SHA.repeat(32));
        assert_eq!(
            parsed.policy,
            super::super::cloud_backup::fake::policy_capture()
        );
    }

    #[test]
    fn parse_rejects_unknown_fields_wrong_schema_and_non_rekey_bundles() {
        let b = sealed(sample(), None);
        let mut value = serde_json::to_value(&b).unwrap();
        value["config"]["accounts"][0]["password"] = json!("$argon2id$...");
        assert!(parse(&serde_json::to_vec(&value).unwrap()).is_err());
        let mut value = serde_json::to_value(&b).unwrap();
        value["schema"] = json!("vlite.recovery-bundle/3");
        assert!(parse(&serde_json::to_vec(&value).unwrap()).is_err());
        let mut value = serde_json::to_value(&b).unwrap();
        value["rekey_only"] = json!(false);
        assert!(parse(&serde_json::to_vec(&value).unwrap()).is_err());
        assert!(parse(&vec![b' '; MAX_BYTES as usize + 1]).is_err());
        // Review F004-VALIDATE: the policy capture is held to the admitted
        // policy's retention bounds.
        for (field, bad) in [("keep_sets", 0), ("keep_sets", 1001), ("keep_days", 0)] {
            let mut value = serde_json::to_value(&b).unwrap();
            value["policy"][field] = json!(bad);
            let error = reparse(&value).err().unwrap();
            assert_eq!(error, "the recovery bundle policy capture is invalid");
        }
    }

    #[test]
    fn stability_check_detects_a_changed_configuration() {
        let a = sample();
        let mut b = sample();
        assert!(stable(&a, &b).is_ok());
        b.webhook_subscriptions = 3;
        assert_eq!(stable(&a, &b).unwrap_err().code, "recovery_config_unstable");
    }

    #[test]
    fn import_writes_loadable_rekeyed_stores_and_refuses_reuse() {
        let dir = tempfile::tempdir().unwrap();
        let b = sealed(sample(), Some(7));
        let fresh = ("Restore-Admin", "correct horse battery staple");
        let report = import(&b, dir.path(), fresh).unwrap();
        assert_eq!(report["accounts_imported_disabled"], 2);
        assert_eq!(report["accounts_written"], 3);
        assert_eq!(report["fresh_admin"], "restore-admin");
        assert_eq!(report["credentials_to_reissue"][0]["id"], "abcdefghijkl");
        assert_eq!(report["webhook_subscriptions_to_recreate"], 2);
        assert!(!dir.path().join("credentials.json").exists());
        assert!(!dir.path().join("webhooks.json").exists());
        let tenants = super::super::tenants::Store::load(dir.path()).unwrap();
        assert_eq!(tenants.name(&"c".repeat(32)).as_deref(), Some("Contoso"));
        assert!(import(&b, dir.path(), fresh).is_err());
    }

    #[test]
    fn import_refuses_any_pre_existing_entry() {
        let fresh = ("restore-admin", "correct horse battery staple");
        for existing in [
            "credentials.json",
            "webhooks.json",
            "next-startup",
            "unrelated.txt",
            ".hidden",
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(existing), b"{}").unwrap();
            let b = sealed(sample(), None);
            assert!(import(&b, dir.path(), fresh).is_err(), "{existing}");
            assert!(!dir.path().join("users.json").exists());
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        let b = sealed(sample(), None);
        assert!(import(&b, dir.path(), fresh).is_err());
    }

    #[test]
    fn a_failed_import_leaves_the_directory_empty() {
        // An imported account collides with the fresh admin: nothing stays.
        let dir = tempfile::tempdir().unwrap();
        let b = sealed(sample(), None);
        let error = import(&b, dir.path(), ("ops", "correct horse battery staple")).unwrap_err();
        assert!(error.to_string().contains("already used"), "{error}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_failure_after_the_account_store_is_persisted_leaves_the_directory_empty() {
        // Review N-05: the importer cleans up after every step, including a
        // directory sync that fails once users.json is in place.
        let dir = tempfile::tempdir().unwrap();
        let b = sealed(sample(), None);
        super::super::users::REKEY_SYNC_FAULT.with(|f| f.set(true));
        let result = import(
            &b,
            dir.path(),
            ("restore-admin", "correct horse battery staple"),
        );
        super::super::users::REKEY_SYNC_FAULT.with(|f| f.set(false));
        let error = result.unwrap_err();
        assert!(error.to_string().contains("directory sync"), "{error}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_import_removes_only_the_files_it_created() {
        // Review NEW-FW3-02: another writer creates stores after the
        // empty-directory check; the losing import keeps the winner's files.
        let fresh = ("restore-admin", "correct horse battery staple");
        let names = ["users.json", "tenants.json"];
        for winner in [&names[..], &names[1..]] {
            let dir = tempfile::tempdir().unwrap();
            let b = sealed(sample(), None);
            let files: Vec<&'static str> = winner.to_vec();
            super::super::users::REKEY_BEFORE_PERSIST.with(|h| {
                *h.borrow_mut() = Some(Box::new(move |d: &FilePath| {
                    for name in files {
                        std::fs::write(d.join(name), name.as_bytes()).unwrap();
                    }
                }));
            });
            let result = import(&b, dir.path(), fresh);
            super::super::users::REKEY_BEFORE_PERSIST.with(|h| h.borrow_mut().take());
            assert!(result.is_err(), "{winner:?}");
            for name in winner {
                assert_eq!(
                    std::fs::read(dir.path().join(name)).ok().as_deref(),
                    Some(name.as_bytes()),
                    "the import removed the winner's {name}"
                );
            }
            let left = std::fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(left, winner.len(), "{winner:?}");
        }
    }

    #[test]
    fn tenant_import_error_defers_cleanup_to_its_caller() {
        // A failed load after tenants.json is persisted leaves the file and
        // its record to `import`, which owns cleanup of every step.
        let dir = tempfile::tempdir().unwrap();
        let invalid: Vec<super::super::tenants::Tenant> =
            serde_json::from_value(json!([{"id": "invalid", "name": "", "max_vectors": null}]))
                .unwrap();
        let mut created = Vec::new();
        let result = super::super::tenants::recovery_import(dir.path(), &invalid, &mut created);
        assert!(result.is_err());
        let path = dir.path().join("tenants.json");
        assert_eq!(created, vec![path.clone()]);
        assert!(path.exists());
    }

    #[test]
    fn a_reference_to_a_missing_tenant_is_refused_by_parse_and_import() {
        let mut config = sample();
        config.tenants.clear();
        assert_eq!(
            certify(&config).unwrap_err(),
            "an account names a tenant the configuration does not hold"
        );
        let b = sealed(config, None);
        assert!(reparse(&serde_json::to_value(&b).unwrap()).is_err());
        let dir = tempfile::tempdir().unwrap();
        let fresh = ("restore-admin", "correct horse battery staple");
        assert!(import(&b, dir.path(), fresh).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        // The same for a tenant-bound credential.
        let mut config = sample();
        config.credentials[0].tenant_id = Some("d".repeat(32));
        assert_eq!(
            certify(&config).unwrap_err(),
            "a credential names a tenant the configuration does not hold"
        );
        config.credentials[0].tenant_id = Some("c".repeat(32));
        assert!(certify(&config).is_ok());
    }

    /// Twelve lowercase letters, unique per `i`: a valid credential ID,
    /// account name and secret-reference suffix.
    fn letters(mut i: usize) -> String {
        (0..12)
            .map(|_| {
                let c = char::from(b'a' + (i % 26) as u8);
                i /= 26;
                c
            })
            .collect()
    }

    #[test]
    fn over_count_configurations_are_refused_and_each_limit_is_admitted() {
        // Review M01: the count bound is its own refusal, at each list's limit.
        const TOO_MANY: &str = "the recovery configuration has too many entries";
        fn tenants(c: &mut Config, n: usize) {
            c.accounts.retain(|a| a.tenant_id.is_none());
            c.tenants = (0..n)
                .map(|i| {
                    serde_json::from_value(json!({"id": format!("{i:032x}"), "name": letters(i)}))
                        .unwrap()
                })
                .collect();
        }
        fn accounts(c: &mut Config, n: usize) {
            let account = c.accounts[0].clone();
            c.accounts = (0..n)
                .map(|i| super::super::users::RecoveryAccount {
                    username: letters(i),
                    ..account.clone()
                })
                .collect();
        }
        fn credentials(c: &mut Config, n: usize) {
            let credential = c.credentials[0].clone();
            c.credentials = (0..n)
                .map(|i| super::super::credentials::RecoveryCredential {
                    id: letters(i),
                    ..credential.clone()
                })
                .collect();
        }
        fn references(c: &mut Config, n: usize) {
            c.secret_references = (0..n)
                .map(|i| reference(&format!("ref_{}", letters(i)), true, "provision"))
                .collect();
        }
        type Fill = fn(&mut Config, usize);
        let lists: [(&str, usize, Fill); 4] = [
            ("tenants", MAX_ENTRIES, tenants),
            ("accounts", MAX_ENTRIES, accounts),
            ("credentials", 64 * MAX_ENTRIES, credentials),
            ("secret references", 64, references),
        ];
        for (list, limit, fill) in lists {
            let mut c = sample();
            fill(&mut c, limit);
            assert_eq!(certify(&c), Ok(()), "{list} at the limit");
            let mut c = sample();
            fill(&mut c, limit + 1);
            assert_eq!(certify(&c), Err(TOO_MANY), "{list} over the limit");
        }
    }

    #[test]
    fn secret_reference_shape_is_enforced_at_each_bound() {
        // Review M08: name 1..=64 of [a-z_], action at most 256 without controls.
        let with = |name: &str, action: &str| {
            let mut c = sample();
            c.secret_references = vec![reference(name, true, action)];
            certify(&c)
        };
        let (name_64, name_65) = ("a".repeat(64), "a".repeat(65));
        let (action_256, action_257) = ("x".repeat(256), "x".repeat(257));
        assert_eq!(with(&name_64, &action_256), Ok(()));
        assert_eq!(with("a_b", ""), Ok(()));
        for (name, action) in [
            ("", "x"),
            (name_65.as_str(), "x"),
            ("Admin", "x"),
            ("admin1", "x"),
            ("admin-token", "x"),
            ("admin token", "x"),
            ("admin", action_257.as_str()),
            ("admin", "line\nbreak"),
            ("admin", "tab\there"),
            // Review F-004: a non-ASCII name (two bytes, neither [a-z_]).
            ("\u{00e9}", "provision"),
        ] {
            assert_eq!(
                with(name, action),
                Err("a secret reference is invalid or duplicated"),
                "{name:?} {action:?}"
            );
        }
    }

    #[test]
    fn live_capture_certifies_cross_store_references() {
        // Review M11: an inconsistent live configuration is refused at capture,
        // not discovered at restore.
        let dir = tempfile::tempdir().unwrap();
        let fresh = ("restore-admin", "correct horse battery staple");
        import(&sealed(sample(), None), dir.path(), fresh).unwrap();
        let settings = super::super::users::Settings {
            idle: std::time::Duration::from_secs(600),
            lifetime: std::time::Duration::from_secs(3600),
            https: false,
            loopback_only: true,
            trusted_proxy: false,
        };
        let users = super::super::users::Accounts::load(dir.path(), &settings).unwrap();
        let tenants = super::super::tenants::Store::load(dir.path()).unwrap();
        let mut admin = super::super::admin::AdminState::default();
        admin.users = Some(std::sync::Arc::new(users));
        admin.tenants = Some(std::sync::Arc::new(tenants));
        let webhooks = super::super::webhooks::Dispatcher::default();
        let config = capture(&admin, &webhooks, 1).unwrap();
        assert!(config.accounts.iter().any(|a| a.tenant_id.is_some()));

        // The tenant store loses the tenant an account is bound to.
        let empty = tempfile::tempdir().unwrap();
        let tenants = super::super::tenants::Store::load(empty.path()).unwrap();
        admin.tenants = Some(std::sync::Arc::new(tenants));
        let error = capture(&admin, &webhooks, 1).err().unwrap();
        assert_eq!(error.code, "recovery_config_inconsistent");
        assert!(
            error.message.contains("names a tenant"),
            "{}",
            error.message
        );
    }

    #[test]
    fn duplicates_and_malformed_entries_fail_certification() {
        let mut c = sample();
        c.tenants.push(c.tenants[0].clone());
        assert!(certify(&c).is_err());
        let mut c = sample();
        c.accounts.push(c.accounts[0].clone());
        assert!(certify(&c).is_err());
        let mut c = sample();
        c.credentials.push(c.credentials[0].clone());
        assert_eq!(certify(&c).unwrap_err(), "a credential ID is duplicated");
        let mut c = sample();
        c.secret_references.push(c.secret_references[0].clone());
        assert!(certify(&c).is_err());
        let mut c = sample();
        c.excluded.pop();
        assert!(certify(&c).is_err());
        for broken in [
            json!({"operations": []}),
            json!({"operations": ["no_such_operation"]}),
            json!({"state": "resurrected"}),
            json!({"id": "short"}),
            json!({"collections": []}),
            json!({"tenant_id": "not-hex"}),
        ] {
            let mut value = serde_json::to_value(&sample().credentials[0]).unwrap();
            for (k, v) in broken.as_object().unwrap() {
                value[k] = v.clone();
            }
            let mut c = sample();
            c.credentials = vec![serde_json::from_value(value).unwrap()];
            assert!(certify(&c).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_credential_with_unknown_or_secret_fields_is_refused() {
        // RB-03: the credential entry is a closed shape, not free JSON.
        let b = sealed(sample(), None);
        for (field, value) in [
            ("secret_sha256", json!("ab".repeat(32))),
            ("secret", json!("vlite_live_secret")),
            ("lineage", json!("00000000000000aa")),
        ] {
            let mut v = serde_json::to_value(&b).unwrap();
            v["config"]["credentials"][0][field] = value;
            assert!(reparse(&v).is_err(), "{field}");
        }
    }

    #[test]
    fn parse_errors_do_not_echo_bundle_values() {
        // RB-06: no serde diagnostic reaches the caller.
        const MARK: &str = "SYNTHETIC-MARKER-7f3a";
        let b = sealed(sample(), None);
        let mut cases = Vec::new();
        let mut v = serde_json::to_value(&b).unwrap();
        v["config"][MARK] = json!(1);
        cases.push(v);
        let mut v = serde_json::to_value(&b).unwrap();
        v["config"]["accounts"][0]["role"] = json!(MARK);
        cases.push(v);
        let mut v = serde_json::to_value(&b).unwrap();
        v["config"]["credentials"][0]["state"] = json!(MARK);
        cases.push(v);
        let mut v = serde_json::to_value(&b).unwrap();
        v["database_sha256"] = json!(MARK);
        cases.push(v);
        for case in cases {
            let error = reparse(&case).err().unwrap();
            assert!(!error.contains(MARK), "{error}");
        }
        assert!(!parse(MARK.as_bytes()).err().unwrap().contains(MARK));
    }

    #[test]
    fn only_server_written_admin_entries_are_recognized() {
        for name in [
            "users.json",
            "tenants.json",
            "credentials.json",
            "webhooks.json",
            "webhooks.cursor.tmp",
            "audit.1.jsonl",
            "next-startup",
            "control-state.lock",
            "read-only-token-revocations.json",
            ".tmpAbC123",
            "backup-1700000000000-1.vlite",
            "backup-1700000000000-1.vlite.manifest.json",
            "restore-1700000000000-2.vlite",
            "disk-ann-7.dann",
        ] {
            assert!(recognized(name, false), "{name}");
        }
        for name in ["cloud-backup", "compaction", "lost+found"] {
            assert!(recognized(name, true), "{name}");
        }
        for name in [
            "unrecognized-policy.json",
            "users.json.bak",
            "disk-ann-x.dann",
            "backup-../x.vlite",
            "tls.key",
            // Review RB02-TEMP: only the temporary-file helper's exact shape.
            ".tmp",
            ".tmpAbC12",
            ".tmpAbC1234",
            ".tmpAbC12!",
            ".tmp-..-x",
            ".tmpsecret.json",
            // Review F-003: six bytes, but not six ASCII alphanumerics.
            ".tmp\u{00e9}abcd",
        ] {
            assert!(!recognized(name, false), "{name}");
        }
        assert!(!recognized(".tmpAbC123", true));
        assert!(!recognized("read-only-token-revocations.json", true));
        assert!(!migration_sidecar_known(
            "read-only-token-revocations.json",
            false,
            true
        ));
        assert!(!recognized("users.json", true));
        assert!(!recognized("staging", true));

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("users.json"), b"[]").unwrap();
        std::fs::create_dir(dir.path().join("cloud-backup")).unwrap();
        // A durable read-only revocation must not block publishing a base.
        std::fs::write(dir.path().join(admin::TOKEN_REVOCATIONS), b"[]").unwrap();
        assert!(check_directory(dir.path()).is_ok());
        std::fs::write(dir.path().join("unrecognized-policy.json"), b"{}").unwrap();
        let error = check_directory(dir.path()).unwrap_err();
        assert_eq!(error.code, "recovery_config_unrecognized");
        assert!(!error.message.contains("unrecognized-policy"));
    }

    #[test]
    fn refusals_name_unsupported_profiles() {
        assert_eq!(
            refusal(true, false).unwrap().0,
            "encrypted_cloud_backup_unqualified"
        );
        assert!(refusal(true, true).is_none());
        assert!(refusal(false, false).is_none());
        assert!(refusal(false, true).is_none());
    }

    #[test]
    fn a_memory_bundle_is_v2_and_carries_its_bindings_unchanged() {
        let b = sealed_with_memory();
        assert_eq!(b.schema, SCHEMA_V2);
        let bytes = serde_json::to_vec(&b).unwrap();
        let parsed = parse(&bytes).unwrap();
        assert_eq!(memory_set(&parsed).unwrap(), Some(memory_bindings()));
        assert_eq!(
            memory_summary(&memory_bindings()),
            json!({"bindings":2,"active":1,"retired":1,"principals_to_rekey":1})
        );
        // A bundle without memory stays byte-for-byte a `/1` bundle.
        let plain = serde_json::to_value(sealed(sample(), None)).unwrap();
        assert_eq!(plain["schema"], json!(SCHEMA));
        assert!(plain.get("memory_bindings").is_none());
        assert_eq!(memory_set(&reparse(&plain).unwrap()).unwrap(), None);
    }

    #[test]
    fn the_memory_section_must_match_the_schema_and_validate() {
        let with = serde_json::to_value(sealed_with_memory()).unwrap();
        let without = serde_json::to_value(sealed(sample(), None)).unwrap();
        let mut v1_with = with.clone();
        v1_with["schema"] = json!(SCHEMA);
        let mut v2_without = without.clone();
        v2_without["schema"] = json!(SCHEMA_V2);
        for case in [v1_with, v2_without] {
            assert_eq!(
                reparse(&case).err().unwrap(),
                "the recovery bundle memory section does not match its schema"
            );
        }
        let invalid = "the recovery bundle memory bindings are invalid";
        let mut unknown = with.clone();
        unknown["memory_bindings"]["bindings"][0]["extra"] = json!(1);
        let mut principal = with.clone();
        principal["memory_bindings"]["bindings"][1]["grants"][0]["principal"] =
            json!("SYNTHETIC-MARKER");
        let mut empty = with.clone();
        empty["memory_bindings"]["bindings"] = json!([]);
        let mut not_a_document = with;
        not_a_document["memory_bindings"] = json!("bindings");
        for case in [unknown, principal, empty, not_a_document] {
            let error = reparse(&case).err().unwrap();
            assert_eq!(error, invalid);
        }
    }
}
