//! Immutable, explicit ABSENT seed origins. This is C1, not reader admission.
#![allow(dead_code)] // WP-B4 owns production consumption of the read-only verifier.

use super::*;
use crate::server::{
    cloud_backup::{self as cloud, Cond, ObjectStore, Sets, StoreError, Target},
    reader_apply::{
        closure::{self, ObjectRef},
        enrollment::VerifiedEnrollment,
    },
};

const MAX_BYTES: u64 = 65_536;

#[cfg(test)]
mod local_fault {
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Site {
        PristinePresent,
        OwnStagingSync,
        LocalPresent,
        LocalExistingRead,
        LocalRaceRead,
        LocalSync,
        LocalReadback,
        SeedPresent,
        SeedPreflightRead,
        Seed,
        SeedRead,
    }

    struct Fault {
        site: Site,
        prepare: Option<Box<dyn FnOnce()>>,
    }

    thread_local! {
        static FAULT: RefCell<Option<Fault>> = const { RefCell::new(None) };
    }

    pub(super) struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            let unused = FAULT.with_borrow_mut(Option::take);
            if !std::thread::panicking() {
                assert!(unused.is_none(), "armed local-I/O site was not reached");
            }
        }
    }

    pub(super) fn arm(site: Site) -> Guard {
        arm_with(site, None)
    }

    pub(super) fn arm_with(site: Site, prepare: Option<Box<dyn FnOnce()>>) -> Guard {
        FAULT.with_borrow_mut(|fault| {
            assert!(fault.is_none(), "only one local-I/O fault may be armed");
            *fault = Some(Fault { site, prepare });
        });
        Guard
    }

    pub(super) fn prepare(site: Site) {
        let prepare = FAULT.with_borrow_mut(|fault| {
            fault
                .as_mut()
                .filter(|fault| fault.site == site)
                .and_then(|fault| fault.prepare.take())
        });
        if let Some(prepare) = prepare {
            prepare();
        }
    }

    pub(super) fn check(site: Site) -> std::io::Result<()> {
        let armed = FAULT.with_borrow_mut(|fault| {
            if fault.as_ref().is_some_and(|fault| fault.site == site) {
                fault.take();
                true
            } else {
                false
            }
        });
        if armed {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        } else {
            Ok(())
        }
    }
}

// Match each seed helper's I/O-to-ApiError boundary, before the site's own mapper.
macro_rules! local_io {
    ($site:ident, $call:expr, $error:ident) => {{
        #[cfg(test)]
        {
            match local_fault::check(local_fault::Site::$site) {
                Ok(()) => $call,
                Err(error) => Err(error).map_err(|_| $error()),
            }
        }
        #[cfg(not(test))]
        {
            $call
        }
    }};
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum AuthorizationError {
    Refused(Code),
    Pending(Pending),
    Unsupported(Support),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Code {
    MissingAuthorization,
    Schema,
    NonCanonical,
    Capacity,
    Approval,
    Tenant,
    Lineage,
    Identity,
    Target,
    Path,
    Digest,
    Etag,
    MissingIntent,
    MissingReceipt,
    MissingRequest,
    ReceiptBinding,
    Publication,
    LegacyOrigin,
    Configuration,
    LiveBinding,
    Conflict,
    ReadbackMismatch,
    Store,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Pending {
    Readback,
    Unreadable,
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Support {
    TenantProvenance,
}

type Result<T> = std::result::Result<T, AuthorizationError>;

fn refused(code: Code) -> AuthorizationError {
    AuthorizationError::Refused(code)
}

#[derive(Clone, Debug)]
pub(in crate::server) struct AbsentSeedApproval {
    tenant: String,
}

impl AbsentSeedApproval {
    pub(in crate::server) fn new(tenant: String, version: &str) -> Result<Self> {
        if !is_hex(&tenant, 32) {
            return Err(refused(Code::Tenant));
        }
        if version != "absent-v1" {
            return Err(refused(Code::Approval));
        }
        Ok(Self { tenant })
    }
}

pub(in crate::server::tenant_provisioning) fn api(error: AuthorizationError) -> ApiError {
    let (status, code) = match error {
        AuthorizationError::Pending(_) => {
            (StatusCode::SERVICE_UNAVAILABLE, "cloud_store_unavailable")
        }
        AuthorizationError::Unsupported(_) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "seed_configuration_unsupported",
        ),
        AuthorizationError::Refused(Code::Store) => (StatusCode::BAD_GATEWAY, "cloud_store_failed"),
        AuthorizationError::Refused(_) => (StatusCode::CONFLICT, "seed_publish_receipt_mismatch"),
    };
    ApiError::new(
        status,
        code,
        format!("seed origin verification refused: {error:?}; artifacts are preserved"),
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    schema: String,
    mode: String,
}

fn approval() -> Approval {
    Approval {
        schema: "vlite.seed-no-readers-approval/1".into(),
        mode: "absent".into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Locator {
    account: String,
    container: String,
    coordination_container: String,
    prefix: String,
    // Missing is not interchangeable with explicit null; canonical decoding checks that.
    endpoint: Option<String>,
}

impl From<&Target> for Locator {
    fn from(target: &Target) -> Self {
        Self {
            account: target.account.clone(),
            container: target.container.clone(),
            coordination_container: target
                .coordination_container
                .as_ref()
                .unwrap_or(&target.container)
                .clone(),
            prefix: target.prefix.clone(),
            endpoint: target.endpoint.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: String,
    tenant_id: String,
    installation_id: String,
    scope_id: String,
    seed_id: String,
    seed_configuration_digest: String,
    archive_target: Locator,
    archive_target_sha256: String,
    no_readers_approval: Approval,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    schema: String,
    tenant_id: String,
    installation_id: String,
    scope_id: String,
    seed_id: String,
    lineage: String,
    archive_target: Locator,
    archive_target_sha256: String,
    seed_configuration_digest: String,
    database_digest: String,
    no_readers_approval: Approval,
    approval_request: ObjectRef,
    seed_receipt: ObjectRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovedReceipt {
    schema: String,
    seed_receipt_digest: String,
    writer_id: String,
    epoch: u64,
    head: crate::server::authority::HeadRef,
    tenant_id: String,
    installation_id: String,
    scope_id: String,
    seed_id: String,
    lineage: String,
    archive_target: Locator,
    archive_target_sha256: String,
    no_readers_approval: Approval,
    seed_intent: ObjectRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorization {
    schema: String,
    tenant_id: String,
    installation_id: String,
    scope_id: String,
    seed_id: String,
    lineage: String,
    archive_target: Locator,
    archive_target_sha256: String,
    seed_configuration_digest: String,
    no_readers_approval: Approval,
    approval_request: ObjectRef,
    seed_intent: ObjectRef,
    seed_receipt: ObjectRef,
    seed_publish_receipt: ObjectRef,
}

fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(|_| refused(Code::Schema))?;
    bounded(&bytes)?;
    Ok(bytes)
}

fn bounded(bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(refused(Code::Capacity));
    }
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    bounded(bytes)?;
    let value = serde_json::from_slice(bytes).map_err(|_| refused(Code::Schema))?;
    if canonical(&value)? != bytes {
        return Err(refused(Code::NonCanonical));
    }
    Ok(value)
}

fn store_error(error: StoreError) -> AuthorizationError {
    match error {
        StoreError::Unknown(_) => AuthorizationError::Pending(Pending::Unreadable),
        StoreError::TooLarge => refused(Code::Capacity),
        _ => refused(Code::Store),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Retained {
    reference: ObjectRef,
    bytes: Vec<u8>,
}

fn read(store: &dyn ObjectStore, name: &str) -> Result<Option<Retained>> {
    let blob = match store.get(name, MAX_BYTES) {
        Ok(blob) => blob,
        Err(StoreError::NotFound) => return Ok(None),
        Err(error) => return Err(store_error(error)),
    };
    bounded(&blob.bytes)?;
    if blob.etag.is_empty() {
        return Err(refused(Code::Etag));
    }
    Ok(Some(Retained {
        reference: ObjectRef {
            name: name.into(),
            sha256: sha256_hex(&blob.bytes),
            etag: blob.etag,
        },
        bytes: blob.bytes,
    }))
}

fn retain(store: &dyn ObjectStore, name: &str, bytes: &[u8]) -> Result<ObjectRef> {
    bounded(bytes)?;
    if let Some(found) = read(store, name)? {
        return if found.bytes == bytes {
            Ok(found.reference)
        } else {
            Err(refused(Code::Conflict))
        };
    }
    let success = match store.put(name, bytes, Cond::Create) {
        Ok(_) => true,
        Err(StoreError::Conflict | StoreError::Unknown(_)) => false,
        Err(error) => return Err(store_error(error)),
    };
    let found = match read(store, name) {
        Ok(Some(found)) => found,
        Ok(None) | Err(AuthorizationError::Pending(_)) => {
            return Err(AuthorizationError::Pending(Pending::Readback));
        }
        Err(error) => return Err(error),
    };
    if found.bytes != bytes {
        return Err(refused(if success {
            Code::ReadbackMismatch
        } else {
            Code::Conflict
        }));
    }
    Ok(found.reference)
}

const LEAVES: [&str; 5] = [
    "approval-request.json",
    "seed-receipt.json",
    "seed-intent.json",
    "seed-publish-receipt.json",
    "no-readers-authorization.json",
];

fn names(prefix: &str, tenant: &str) -> [String; 5] {
    LEAVES.map(|leaf| format!("{prefix}seed-origins/v1/{tenant}/{leaf}"))
}

fn local_receipt(input: &bootstrap::Publish<'_>) -> PathBuf {
    input
        .staging
        .join(format!("{}.seed-publish-receipt.json", input.seed_id))
}

pub(super) fn legacy_preflight(input: &bootstrap::Publish<'_>) -> Result<()> {
    let (store, prefix) = input.sets.coordination();
    let page = store
        .list_page(&format!("{prefix}seed-origins/v1/"), None, 1)
        .map_err(store_error)?;
    if !page.names.is_empty() || page.next_marker.is_some() {
        return Err(refused(Code::Approval));
    }
    Ok(())
}

fn approved_staging(input: &bootstrap::Publish<'_>, request_digest: &str) -> PathBuf {
    input
        .staging
        .join(format!("{}.seed-absent-v1-{request_digest}", input.seed_id))
}

fn authority_read_error(error: crate::server::authority::AuthorityError) -> AuthorizationError {
    use crate::server::authority::AuthorityError;
    match error {
        AuthorityError::Unavailable | AuthorityError::Unresolved => {
            AuthorizationError::Pending(Pending::Unreadable)
        }
        _ => refused(Code::Store),
    }
}

fn pristine_local_paths(input: &bootstrap::Publish<'_>, request_digest: &str) -> Result<()> {
    let (database, receipt) =
        paths(input.staging, input.seed_id).map_err(|_| refused(Code::Identity))?;
    for path in [
        database,
        receipt,
        local_receipt(input),
        approved_staging(input, request_digest),
        input
            .staging
            .join(format!("{}.seed-absent-v1", input.seed_id)),
    ] {
        if local_io!(PristinePresent, present(&path), staging_unavailable)
            .map_err(|error| api_error(error, Code::Store))?
        {
            return Err(refused(Code::LegacyOrigin));
        }
    }
    Ok(())
}

pub(super) fn pristine_history(input: &bootstrap::Publish<'_>) -> Result<()> {
    if input
        .sets
        .owner()
        .map_err(|error| api_error(error, Code::LegacyOrigin))?
        .is_some()
    {
        return Err(refused(Code::LegacyOrigin));
    }
    let listing = input
        .sets
        .list()
        .map_err(|error| api_error(error, Code::LegacyOrigin))?;
    if !listing.sets.is_empty() || !listing.tombstoned.is_empty() {
        return Err(refused(Code::LegacyOrigin));
    }
    let (store, prefix) = input.sets.coordination();
    for root in ["reader-pins/", "writer-attempts/"] {
        let page = store
            .list_page(&format!("{prefix}{root}"), None, 1)
            .map_err(store_error)?;
        if !page.names.is_empty() || page.next_marker.is_some() {
            return Err(refused(Code::LegacyOrigin));
        }
    }
    Ok(())
}

fn pristine_seed_origins(input: &bootstrap::Publish<'_>, request: &str) -> Result<()> {
    let (store, prefix) = input.sets.coordination();
    let page = store
        .list_page(&format!("{prefix}seed-origins/v1/"), None, 2)
        .map_err(store_error)?;
    if page.names.iter().any(|name| name != request) || page.next_marker.is_some() {
        return Err(refused(Code::LegacyOrigin));
    }
    Ok(())
}

fn pristine(input: &bootstrap::Publish<'_>, request: &str, request_digest: &str) -> Result<()> {
    pristine_local_paths(input, request_digest)?;
    match input.authority.read() {
        Err(crate::server::authority::AuthorityError::Missing) => {}
        Ok(_) => return Err(refused(Code::LegacyOrigin)),
        Err(error) => return Err(authority_read_error(error)),
    }
    pristine_history(input)?;
    pristine_seed_origins(input, request)
}

fn own_staging(
    input: &bootstrap::Publish<'_>,
    request: &str,
    request_digest: &str,
) -> Result<PathBuf> {
    let path = approved_staging(input, request_digest);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_dir() => return Ok(path),
        Ok(_) => return Err(refused(Code::LegacyOrigin)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
    }
    pristine(input, request, request_digest)?;
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => {}
                Ok(_) => return Err(refused(Code::LegacyOrigin)),
                Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
            }
        }
        Err(_) => return Err(AuthorizationError::Pending(Pending::Unreadable)),
    }
    local_io!(OwnStagingSync, sync_directory(input.staging), failed)
        .map_err(|error| api_error(error, Code::Store))?;
    Ok(path)
}

fn write_local(input: &bootstrap::Publish<'_>, bytes: &[u8]) -> Result<()> {
    bounded(bytes)?;
    let path = local_receipt(input);
    if local_io!(LocalPresent, present(&path), staging_unavailable)
        .map_err(|error| api_error(error, Code::Store))?
    {
        let found = local_io!(
            LocalExistingRead,
            read_regular_within(&path, MAX_BYTES),
            staging_unavailable
        )
        .map_err(|error| api_error(error, Code::ReceiptBinding))?
        .ok_or_else(|| refused(Code::Capacity))?;
        return if found == bytes {
            Ok(())
        } else {
            Err(refused(Code::Conflict))
        };
    }
    #[cfg(test)]
    local_fault::prepare(local_fault::Site::LocalRaceRead);
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let found = local_io!(
                LocalRaceRead,
                read_regular_within(&path, MAX_BYTES),
                staging_unavailable
            )
            .map_err(|error| api_error(error, Code::ReceiptBinding))?
            .ok_or_else(|| refused(Code::Capacity))?;
            return if found == bytes {
                Ok(())
            } else {
                Err(refused(Code::Conflict))
            };
        }
        Err(_) => return Err(refused(Code::Store)),
    };
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| refused(Code::Store))?;
    drop(file);
    local_io!(LocalSync, sync_directory(input.staging), failed)
        .map_err(|error| api_error(error, Code::Store))?;
    if local_io!(
        LocalReadback,
        read_regular_within(&path, MAX_BYTES),
        staging_unavailable
    )
    .map_err(|error| api_error(error, Code::ReceiptBinding))?
    .as_deref()
        != Some(bytes)
    {
        return Err(refused(Code::ReadbackMismatch));
    }
    Ok(())
}

fn api_error(error: ApiError, code: Code) -> AuthorizationError {
    match error.status {
        StatusCode::SERVICE_UNAVAILABLE => AuthorizationError::Pending(Pending::Unreadable),
        StatusCode::BAD_GATEWAY => refused(Code::Store),
        _ => refused(code),
    }
}

fn publication_error(error: ApiError) -> AuthorizationError {
    api_error(error, Code::Publication)
}

pub(in crate::server::tenant_provisioning) fn approved_publish(
    input: &bootstrap::Publish<'_>,
    approved: &AbsentSeedApproval,
    target_bytes: &[u8],
) -> Result<serde_json::Value> {
    bounded(target_bytes)?;
    let reconstructed = SeedConfig::new(
        input.config.dimensions,
        Encryption::None,
        br#"{"mode":"empty"}"#,
    )
    .map_err(|_| refused(Code::Configuration))?;
    if input.config != &reconstructed {
        return Err(refused(Code::Configuration));
    }
    input
        .policy
        .check()
        .map_err(|_| refused(Code::Configuration))?;
    let target: Target = serde_json::from_slice(target_bytes).map_err(|_| refused(Code::Target))?;
    target.validate().map_err(|_| refused(Code::Target))?;
    let (store, prefix) = input.sets.coordination();
    if target.prefix != prefix {
        return Err(refused(Code::Target));
    }
    // Validate the same identity rules as authority creation, without creating it.
    let validation = crate::server::authority::Record {
        schema: "vlite.writer-authority/1".into(),
        installation_id: input.installation.into(),
        scope_id: input.scope.into(),
        lineage: "0000000000000001".into(),
        writer_id: None,
        epoch: 1,
        revision: "00000000000000000000000000000001".into(),
        phase: crate::server::authority::Phase::Recovering,
        base: None,
        head: None,
        claimed_unix_ms: None,
        binding: None,
        writer_profile: Some(crate::server::authority::WriterProfile::DisposableV1),
        maintenance: None,
        planned: None,
    };
    validation.validate().map_err(|_| refused(Code::Identity))?;
    let paths = names(&prefix, &approved.tenant);
    let request = Request {
        schema: "vlite.seed-absent-request/1".into(),
        tenant_id: approved.tenant.clone(),
        installation_id: input.installation.into(),
        scope_id: input.scope.into(),
        seed_id: input.seed_id.into(),
        seed_configuration_digest: input.config.digest(),
        archive_target: Locator::from(&target),
        archive_target_sha256: sha256_hex(target_bytes),
        no_readers_approval: approval(),
    };
    let request_bytes = canonical(&request)?;
    let request_digest = sha256_hex(&request_bytes);
    let request_digest = &request_digest[..32];
    let fresh = read(store.as_ref(), &paths[0])?.is_none();
    if fresh {
        pristine(input, &paths[0], request_digest)?;
    }
    let request_ref = retain(store.as_ref(), &paths[0], &request_bytes)?;
    let staging = own_staging(input, &paths[0], request_digest)?;
    let input = &bootstrap::Publish {
        staging: &staging,
        ..*input
    };
    let (_, seed_path) =
        super::paths(input.staging, input.seed_id).map_err(|_| refused(Code::Identity))?;
    if local_io!(SeedPresent, present(&seed_path), staging_unavailable)
        .map_err(|error| api_error(error, Code::ReceiptBinding))?
    {
        local_io!(
            SeedPreflightRead,
            read_regular_within(&seed_path, MAX_BYTES),
            staging_unavailable
        )
        .map_err(|error| api_error(error, Code::ReceiptBinding))?
        .ok_or_else(|| refused(Code::Capacity))?;
    }
    let seed = local_io!(
        Seed,
        seed(input.staging, input.seed_id, input.config, None),
        failed
    )
    .map_err(|error| api_error(error, Code::ReceiptBinding))?;
    let seed_bytes = local_io!(
        SeedRead,
        read_regular_within(&seed_path, MAX_BYTES),
        staging_unavailable
    )
    .map_err(|error| api_error(error, Code::ReceiptBinding))?
    .ok_or_else(|| refused(Code::Capacity))?;
    let retained_seed: SeedReceipt =
        serde_json::from_slice(&seed_bytes).map_err(|_| refused(Code::Schema))?;
    if retained_seed != seed {
        return Err(refused(Code::ReceiptBinding));
    }
    let seed_ref = retain(store.as_ref(), &paths[1], &seed_bytes)?;
    let intent = Intent {
        schema: "vlite.seed-absent-intent/1".into(),
        tenant_id: request.tenant_id.clone(),
        installation_id: request.installation_id.clone(),
        scope_id: request.scope_id.clone(),
        seed_id: request.seed_id.clone(),
        lineage: cloud::lineage_hex(seed.lineage),
        archive_target: request.archive_target.clone(),
        archive_target_sha256: request.archive_target_sha256.clone(),
        seed_configuration_digest: seed.configuration_digest.clone(),
        database_digest: seed.database_digest.clone(),
        no_readers_approval: approval(),
        approval_request: request_ref.clone(),
        seed_receipt: seed_ref.clone(),
    };
    let intent_bytes = canonical(&intent)?;
    // An authority cannot be adopted unless intent was already durably finalized.
    let new_intent = read(store.as_ref(), &paths[2])?.is_none();
    if new_intent {
        match input.authority.read() {
            Err(crate::server::authority::AuthorityError::Missing) => {}
            Ok(_) => return Err(refused(Code::LegacyOrigin)),
            Err(error) => return Err(authority_read_error(error)),
        }
    }
    let intent_ref = retain(store.as_ref(), &paths[2], &intent_bytes)?;
    if new_intent {
        pristine_history(input)?;
        input
            .authority
            .create_profiled(
                input.installation,
                input.scope,
                &intent.lineage,
                Some(crate::server::authority::WriterProfile::DisposableV1),
            )
            .map_err(|error| match error {
                crate::server::authority::AuthorityError::Unavailable
                | crate::server::authority::AuthorityError::Unresolved => {
                    AuthorizationError::Pending(Pending::Readback)
                }
                _ => refused(Code::LegacyOrigin),
            })?;
    } else {
        match input.authority.read() {
            Err(crate::server::authority::AuthorityError::Missing) => pristine_history(input)?,
            Ok(_) => {}
            Err(error) => return Err(authority_read_error(error)),
        }
    }
    let published = bootstrap::publish_seed(input, &seed, false).map_err(publication_error)?;
    if published.seed_receipt_digest != seed_ref.sha256 {
        return Err(refused(Code::ReceiptBinding));
    }
    let receipt = ApprovedReceipt {
        schema: "vlite.tenant-seed-publish-receipt/2".into(),
        seed_receipt_digest: seed_ref.sha256.clone(),
        writer_id: published.writer_id,
        epoch: published.epoch,
        head: published.head,
        tenant_id: intent.tenant_id.clone(),
        installation_id: intent.installation_id.clone(),
        scope_id: intent.scope_id.clone(),
        seed_id: intent.seed_id.clone(),
        lineage: intent.lineage.clone(),
        archive_target: intent.archive_target.clone(),
        archive_target_sha256: intent.archive_target_sha256.clone(),
        no_readers_approval: approval(),
        seed_intent: intent_ref.clone(),
    };
    let receipt_bytes = canonical(&receipt)?;
    write_local(input, &receipt_bytes)?;
    let receipt_ref = retain(store.as_ref(), &paths[3], &receipt_bytes)?;
    let authorization = Authorization {
        schema: "vlite.seed-no-readers-authorization/1".into(),
        tenant_id: intent.tenant_id.clone(),
        installation_id: intent.installation_id.clone(),
        scope_id: intent.scope_id.clone(),
        seed_id: intent.seed_id.clone(),
        lineage: intent.lineage.clone(),
        archive_target: intent.archive_target.clone(),
        archive_target_sha256: intent.archive_target_sha256.clone(),
        seed_configuration_digest: intent.seed_configuration_digest.clone(),
        no_readers_approval: approval(),
        approval_request: request_ref,
        seed_intent: intent_ref,
        seed_receipt: seed_ref,
        seed_publish_receipt: receipt_ref,
    };
    retain(store.as_ref(), &paths[4], &canonical(&authorization)?)?;
    verify_chain(&Origin {
        sets: input.sets,
        tenant: &approved.tenant,
        installation: input.installation,
        scope: input.scope,
        lineage: &intent.lineage,
        target_bytes,
    })?;
    serde_json::to_value(receipt).map_err(|_| refused(Code::Schema))
}

struct Origin<'a> {
    sets: &'a Sets,
    tenant: &'a str,
    installation: &'a str,
    scope: &'a str,
    lineage: &'a str,
    target_bytes: &'a [u8],
}

pub(in crate::server) struct ResolvedSeedOrigin<'a> {
    origin: Origin<'a>,
}

impl<'a> ResolvedSeedOrigin<'a> {
    /// Reserved for WP-B4's held authentic Transfer/slot, not self-declared wire identity.
    pub(in crate::server::tenant_provisioning) fn from_transfer(
        sets: &'a Sets,
        tenant: &'a str,
        installation: &'a str,
        scope: &'a str,
        lineage: &'a str,
        target_bytes: &'a [u8],
    ) -> Self {
        Self {
            origin: Origin {
                sets,
                tenant,
                installation,
                scope,
                lineage,
                target_bytes,
            },
        }
    }

    #[cfg(test)]
    fn for_test(origin: Origin<'a>) -> Self {
        Self { origin }
    }
}

pub(in crate::server) struct RetainedAuthorization<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
    pub etag: &'a str,
    pub expected: &'a ObjectRef,
}

pub(in crate::server) struct VerifiedSeedAbsent {
    reference: ObjectRef,
    configuration_sha256: String,
    seed_receipt_sha256: String,
    tenant: String,
    lineage: String,
    installation: String,
    scope: String,
    seed_id: String,
}

impl VerifiedSeedAbsent {
    pub(in crate::server) fn reference(&self) -> &ObjectRef {
        &self.reference
    }
    pub(in crate::server) fn configuration_sha256(&self) -> &str {
        &self.configuration_sha256
    }
    /// The SHA-256 of the seed receipt's exact bytes (LF included), which
    /// the chain verified against the publish receipt's `seed_receipt_digest`.
    pub(in crate::server) fn seed_receipt_sha256(&self) -> &str {
        &self.seed_receipt_sha256
    }
    pub(in crate::server) fn tenant(&self) -> &str {
        &self.tenant
    }
    pub(in crate::server) fn lineage(&self) -> &str {
        &self.lineage
    }
    pub(in crate::server) fn installation(&self) -> &str {
        &self.installation
    }
    pub(in crate::server) fn scope(&self) -> &str {
        &self.scope
    }
    pub(in crate::server) fn seed_id(&self) -> &str {
        &self.seed_id
    }
}

pub(in crate::server) fn unavailable_origin() -> AuthorizationError {
    AuthorizationError::Unsupported(Support::TenantProvenance)
}

fn check_ref(expected: &ObjectRef, actual: &ObjectRef) -> Result<()> {
    if expected.name != actual.name {
        return Err(refused(Code::Path));
    }
    if expected.sha256 != actual.sha256 {
        return Err(refused(Code::Digest));
    }
    if expected.etag.is_empty() || expected.etag != actual.etag {
        return Err(refused(Code::Etag));
    }
    Ok(())
}

fn verify_chain(origin: &Origin<'_>) -> Result<VerifiedSeedAbsent> {
    if !is_hex(origin.tenant, 32) {
        return Err(refused(Code::Tenant));
    }
    if !is_hex(origin.lineage, 16) || origin.lineage == "0000000000000000" {
        return Err(refused(Code::Lineage));
    }
    bounded(origin.target_bytes)?;
    let target: Target =
        serde_json::from_slice(origin.target_bytes).map_err(|_| refused(Code::Target))?;
    target.validate().map_err(|_| refused(Code::Target))?;
    let (store, prefix) = origin.sets.coordination();
    if target.prefix != prefix {
        return Err(refused(Code::Target));
    }
    let paths = names(&prefix, origin.tenant);
    if read(store.as_ref(), &paths[4])?.is_none() {
        return Err(refused(Code::MissingAuthorization));
    }
    let mut sources = Vec::new();
    for (path, code) in paths.iter().zip([
        Code::MissingRequest,
        Code::MissingReceipt,
        Code::MissingIntent,
        Code::MissingReceipt,
        Code::MissingAuthorization,
    ]) {
        sources.push(read(store.as_ref(), path)?.ok_or_else(|| refused(code))?);
    }
    let request: Request = decode(&sources[0].bytes)?;
    let seed: SeedReceipt =
        serde_json::from_slice(&sources[1].bytes).map_err(|_| refused(Code::Schema))?;
    let intent: Intent = decode(&sources[2].bytes)?;
    let receipt: ApprovedReceipt = decode(&sources[3].bytes)?;
    let authorization: Authorization = decode(&sources[4].bytes)?;
    if request.schema != "vlite.seed-absent-request/1"
        || intent.schema != "vlite.seed-absent-intent/1"
        || receipt.schema != "vlite.tenant-seed-publish-receipt/2"
        || authorization.schema != "vlite.seed-no-readers-authorization/1"
        || seed.schema != RECEIPT_SCHEMA
    {
        return Err(refused(Code::Schema));
    }
    for tenant in [
        &request.tenant_id,
        &intent.tenant_id,
        &receipt.tenant_id,
        &authorization.tenant_id,
    ] {
        if tenant != origin.tenant {
            return Err(refused(Code::Tenant));
        }
    }
    for lineage in [&intent.lineage, &receipt.lineage, &authorization.lineage] {
        if lineage != origin.lineage {
            return Err(refused(Code::Lineage));
        }
    }
    if seed.lineage == 0 || cloud::lineage_hex(seed.lineage) != origin.lineage {
        return Err(refused(Code::Lineage));
    }
    for (installation, scope, seed_id) in [
        (
            &request.installation_id,
            &request.scope_id,
            &request.seed_id,
        ),
        (&intent.installation_id, &intent.scope_id, &intent.seed_id),
        (
            &receipt.installation_id,
            &receipt.scope_id,
            &receipt.seed_id,
        ),
        (
            &authorization.installation_id,
            &authorization.scope_id,
            &authorization.seed_id,
        ),
    ] {
        if installation != origin.installation
            || scope != origin.scope
            || !is_hex(seed_id, 32)
            || seed_id != &seed.operation_id
        {
            return Err(refused(Code::Identity));
        }
    }
    for (locator, digest) in [
        (&request.archive_target, &request.archive_target_sha256),
        (&intent.archive_target, &intent.archive_target_sha256),
        (&receipt.archive_target, &receipt.archive_target_sha256),
        (
            &authorization.archive_target,
            &authorization.archive_target_sha256,
        ),
    ] {
        if locator != &Locator::from(&target) || digest != &sha256_hex(origin.target_bytes) {
            return Err(refused(Code::Target));
        }
    }
    for explicit in [
        &request.no_readers_approval,
        &intent.no_readers_approval,
        &receipt.no_readers_approval,
        &authorization.no_readers_approval,
    ] {
        if explicit != &approval() {
            return Err(refused(Code::Approval));
        }
    }
    if !is_hex(&seed.configuration_digest, 64)
        || !is_hex(&seed.database_digest, 64)
        || request.seed_configuration_digest != seed.configuration_digest
        || intent.seed_configuration_digest != seed.configuration_digest
        || authorization.seed_configuration_digest != seed.configuration_digest
        || intent.database_digest != seed.database_digest
        || receipt.seed_receipt_digest != sources[1].reference.sha256
    {
        return Err(refused(Code::ReceiptBinding));
    }
    for (expected, index) in [
        (&intent.approval_request, 0),
        (&intent.seed_receipt, 1),
        (&receipt.seed_intent, 2),
        (&authorization.approval_request, 0),
        (&authorization.seed_receipt, 1),
        (&authorization.seed_intent, 2),
        (&authorization.seed_publish_receipt, 3),
    ] {
        check_ref(expected, &sources[index].reference)?;
    }
    let archive = origin
        .sets
        .open_archive_ha_at(&receipt.head)
        .map_err(publication_error)?;
    let ha = &archive.manifest;
    let manifest = &ha.manifest;
    let databases: Vec<_> = manifest
        .objects
        .iter()
        .filter(|o| o.role == cloud::ROLE_DATABASE)
        .collect();
    if receipt.writer_id != ha.authority.writer_id
        || receipt.epoch != ha.authority.epoch
        || receipt.head.epoch != receipt.epoch
        || receipt.epoch == 0
        || !is_hex(&receipt.writer_id, 32)
        || manifest.installation_id != origin.installation
        || ha.authority.scope_id != origin.scope
        || ha.authority.lineage != origin.lineage
        || manifest.source_lineage.as_deref() != Some(origin.lineage)
        || manifest.database.format_version != 5
        || manifest.database.live_records != 0
        || receipt.head.index_sha256.is_some()
        || !matches!(databases.as_slice(), [object] if object.sha256 == seed.database_digest)
    {
        return Err(refused(Code::Publication));
    }
    // SeedConfig is unchanged: independently reconstruct its pinned unencrypted configuration.
    let config = SeedConfig::new(
        manifest.database.dimensions,
        Encryption::None,
        br#"{"mode":"empty"}"#,
    )
    .map_err(|_| refused(Code::Configuration))?;
    if config.digest() != seed.configuration_digest {
        return Err(refused(Code::Configuration));
    }
    for source in &sources {
        if read(store.as_ref(), &source.reference.name)?.as_ref() != Some(source) {
            return Err(AuthorizationError::Pending(Pending::Changed));
        }
    }
    Ok(VerifiedSeedAbsent {
        reference: sources[4].reference.clone(),
        configuration_sha256: sha256_hex(&canonical(&approval())?),
        seed_receipt_sha256: sources[1].reference.sha256.clone(),
        tenant: origin.tenant.into(),
        lineage: origin.lineage.into(),
        installation: origin.installation.into(),
        scope: origin.scope.into(),
        seed_id: seed.operation_id,
    })
}

pub(in crate::server) fn load_no_readers_authorization(
    origin: &ResolvedSeedOrigin<'_>,
) -> Result<VerifiedSeedAbsent> {
    verify_chain(&origin.origin)
}

pub(in crate::server) fn verify_no_readers_authorization(
    origin: &ResolvedSeedOrigin<'_>,
    retained: RetainedAuthorization<'_>,
    verified: &VerifiedEnrollment,
    plan: &closure::Plan,
) -> Result<VerifiedSeedAbsent> {
    let context = &origin.origin;
    verified
        .reverify(context.sets)
        .map_err(|_| refused(Code::LiveBinding))?;
    let target = verified.target();
    if target.installation_id != context.installation
        || target.scope_id != context.scope
        || target.lineage != context.lineage
        || target.archive_target_sha256 != sha256_hex(context.target_bytes)
        || target.authority_prefix != context.sets.coordination().1
        || plan.binding.epoch != target.epoch
        || plan.binding.writer != target.writer_id
        || plan.binding.nonce != target.startup_attempt_nonce
        || plan.binding.binding_generation != target.memory_binding_generation
        || plan.route.binding_generation != target.memory_binding_generation
    {
        return Err(refused(Code::LiveBinding));
    }
    let closure::Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
        return Err(refused(Code::Approval));
    };
    let name = &names(&context.sets.coordination().1, context.tenant)[4];
    if retained.name != name || retained.expected != expected {
        return Err(refused(Code::Path));
    }
    bounded(retained.bytes)?;
    let actual = ObjectRef {
        name: retained.name.into(),
        sha256: sha256_hex(retained.bytes),
        etag: retained.etag.into(),
    };
    check_ref(expected, &actual)?;
    let proof = verify_chain(context)?;
    check_ref(&actual, proof.reference())?;
    if plan.inventory.configuration_sha256 != proof.configuration_sha256
        || plan.inventory.desired != 0
        || !plan.inventory.old.is_empty()
        || !plan.inventory.successors.is_empty()
        || !plan.inventory.current.is_empty()
        || !plan.inventory.replacement.is_empty()
        || !plan.inventory.inflight.is_empty()
        || !plan.inventory.restores.is_empty()
        || !plan.route.readers.is_empty()
    {
        return Err(refused(Code::Configuration));
    }
    Ok(proof)
}

#[cfg(test)]
#[path = "no_readers_authorization_tests.rs"]
mod tests;
