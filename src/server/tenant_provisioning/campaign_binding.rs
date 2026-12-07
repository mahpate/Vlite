//! DD-009 E7 item 0 amendment 2 (lane I): `vlite-server tenant-deployment
//! campaign-binding`, the product half of the S8 campaign's
//! `CampaignBinding`. D9 and C4 share that binding (decisions 34(b), 35 and
//! 36(a)), and this verb supplies its product half.
//!
//! A drv step runs it after seed genesis, with the flags the transfer
//! verbs take:
//!
//! ```text
//! vlite-server tenant-deployment campaign-binding --tenant <32 hex>
//!     --authority-target-file <file> [--authority-shared-key-file <file>]
//!     --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]
//! ```
//!
//! On success it writes exactly four lines to stdout, in this order, and
//! nothing else before them. Each is `<marker> <JSON>`: one line of
//! printable ASCII, at most [`MAX_LINE`] bytes, with the JSON in RFC 8785
//! (JCS) form (report 879c99a7 section 4.1's `C`).
//! 1. [`BINDING_MARKER`] and a [`ProductBinding`]: `scope`, `archive` and
//!    `archive_target_digest`. The harness copies these into the campaign
//!    binding verbatim, so the D9 candidate, the C4 packets and lane I's
//!    trusted `Invocation` binding cannot diverge.
//! 2. [`AUTHORIZATION_MARKER`] and a [`SeedAuthorization`]: the exact bytes
//!    of WP-B1's retained `no-readers-authorization.json` in standard
//!    padded base64, with its name, ETag, raw SHA-256 and length. They
//!    become the C4 foundation's `seed_authorization` artifact.
//! 3. [`SEED_INTENT_MARKER`] and a [`SeedIntent`] (item 0 amendment 3, P3):
//!    WP-B1's retained `seed-intent.json`, in the second line's shape.
//! 4. [`SEED_RECEIPT_MARKER`] and a [`SeedReceipt`] (amendment 3, P3): its
//!    retained `seed-receipt.json`, likewise.
//!
//! Lines 2-4 are each one [`ProductObject`]. The harness republishes each
//! object's bytes create-only as an evidence object, so every packet
//! reference is an ordinary evidence reference. The seed-preflight C4 stage
//! is `{kind, seed_intent, seed_receipt}` over the third and fourth lines'
//! republished bytes. B reads the product objects itself and compares
//! their exact bytes, never an ETag.
//!
//! The suffix-live stage has its own read-only verb, `tenant-deployment
//! transfer-stage` (amendment 3 P3). Its one line is [`C4_STAGE_MARKER`]
//! and a [`TransferStage`]: the operation, the attempt and fence the next
//! `work` run claims, and the reservation claim object in
//! [`ProductObject`]'s fields. This file pins that line's form too.
//!
//! The pretty JSON report that `vlite-server` prints after them is not
//! part of the contract.
//!
//! Every value comes from the product, never from the harness:
//! - `scope.installation_id`, `scope_id` and `lineage`: the authority
//!   record, read through the authority target, with the disposable-v1
//!   writer profile;
//! - `scope.tenant_id`: the `--tenant` whose WP-B1 approved chain verifies
//!   against that record and the target file's exact bytes
//!   (`load_no_readers_authorization`);
//! - `scope.authority` and `archive`: [`authority_scope`] and
//!   [`archive_scope`] of the authority target. The authority scope's
//!   `{endpoint}/{container}` is the `authority_store_id` every transfer
//!   binds;
//! - `scope.operations`: [`operations_scope`] of the control target
//!   (`--target-file`) and the operation records' root;
//! - `archive_target_digest`: [`archive_target_digest`] of the authority
//!   target file's exact bytes, which the verified chain names;
//! - the seed authorization: the verified chain's authorization object,
//!   read by its name and checked against its ETag and SHA-256;
//! - the seed intent and receipt: the verified chain's `seed-intent.json`
//!   and `seed-receipt.json`, read the same way.
//!
//! Lane I implements the verb over WP-B1's loader. The tests here cover
//! step 1 and, over fake stores, steps 4-7 (`render`). Steps 2 and 3,
//! connecting and re-reading the authority target, need a live store and
//! are not exercised offline.
#![allow(dead_code)]

use std::path::Path;

use axum::http::StatusCode;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ApiError, Operations, sha256_hex};
use crate::server::{
    cloud_backup::{ObjectStore, Sets, Target},
    control_state::Objects,
    failover::operations::phase_two::lifecycle::{
        canonical_store,
        suffix::qualification::{
            ArchiveTargetDigest, ArchiveTargetSha256, Scope, TrustedStoreResolver,
            TrustedStoreScope,
        },
    },
    reader_apply::closure::ObjectRef,
};

/// The first line's marker, which is also its JSON's `schema`.
pub(super) const BINDING_MARKER: &str = "vlite.dd009-product-binding/1";
/// The second line's marker, which is also its JSON's `schema`.
pub(super) const AUTHORIZATION_MARKER: &str = "vlite.dd009-seed-authorization/1";
/// The third line's marker (amendment 3 P3), which is also its JSON's
/// `schema`.
pub(super) const SEED_INTENT_MARKER: &str = "vlite.dd009-seed-intent/1";
/// The fourth line's marker (amendment 3 P3), which is also its JSON's
/// `schema`.
pub(super) const SEED_RECEIPT_MARKER: &str = "vlite.dd009-seed-receipt/1";
/// `transfer-stage`'s one line's marker (amendment 3 P3), which is also its
/// JSON's `schema`.
pub(super) const C4_STAGE_MARKER: &str = "vlite.dd009-c4-stage/1";
/// Each line's bound, under a console-log record's limit.
pub(super) const MAX_LINE: usize = 16 * 1024;
/// The largest integer RFC 8785 writes exactly: 2^53 - 1.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ProductBindingSchema {
    #[serde(rename = "vlite.dd009-product-binding/1")]
    Only,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SeedAuthorizationSchema {
    #[serde(rename = "vlite.dd009-seed-authorization/1")]
    Only,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SeedIntentSchema {
    #[serde(rename = "vlite.dd009-seed-intent/1")]
    Only,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SeedReceiptSchema {
    #[serde(rename = "vlite.dd009-seed-receipt/1")]
    Only,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum C4StageSchema {
    #[serde(rename = "vlite.dd009-c4-stage/1")]
    Only,
}

/// The first line: the campaign binding's product half.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProductBinding {
    pub schema: ProductBindingSchema,
    pub scope: Scope,
    pub archive: TrustedStoreScope,
    pub archive_target_digest: ArchiveTargetDigest,
}

/// One product object, byte for byte, under its line's schema `S`: the
/// object's exact bytes in standard padded base64, with its product name,
/// product ETag, raw SHA-256 and length. The harness republishes the bytes
/// create-only as an evidence object. `etag` is the product's, and never
/// becomes a packet's `retention_revision` (amendment 3 P3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProductObject<S> {
    pub schema: S,
    pub tenant_id: String,
    pub name: String,
    pub etag: String,
    pub raw_sha256: String,
    pub byte_length: u64,
    pub bytes_base64: String,
}

/// The second line: WP-B1's retained `no-readers-authorization.json`.
pub(super) type SeedAuthorization = ProductObject<SeedAuthorizationSchema>;
/// The third line: WP-B1's retained `seed-intent.json`.
pub(super) type SeedIntent = ProductObject<SeedIntentSchema>;
/// The fourth line: WP-B1's retained `seed-receipt.json`.
pub(super) type SeedReceipt = ProductObject<SeedReceiptSchema>;

/// `transfer-stage`'s one line: the transfer, the attempt and fence the
/// next `work` run claims, and the reservation claim object T ran under,
/// byte for byte in [`ProductObject`]'s fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TransferStage {
    pub schema: C4StageSchema,
    pub tenant_id: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub fence: u64,
    pub name: String,
    pub etag: String,
    pub raw_sha256: String,
    pub byte_length: u64,
    pub bytes_base64: String,
}

fn invalid_target(message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_target", message)
}

fn scope_of(target: &Target, container: &str, prefix: &str) -> Result<TrustedStoreScope, ApiError> {
    target.validate().map_err(invalid_target)?;
    let (endpoint, _) = canonical_store(target, container).map_err(invalid_target)?;
    Ok(TrustedStoreScope {
        resolver_id: TrustedStoreResolver::Only,
        endpoint,
        account: target.account.clone(),
        container: container.to_owned(),
        prefix: prefix.to_owned(),
    })
}

/// The authority's scope: the target's coordination container (its data
/// container when it names none) and its prefix, where the authority
/// record and the lifecycle guard live.
pub(super) fn authority_scope(target: &Target) -> Result<TrustedStoreScope, ApiError> {
    let container = target
        .coordination_container
        .as_deref()
        .unwrap_or(&target.container);
    scope_of(target, container, &target.prefix)
}

/// The archive's scope: the target's data container and its prefix.
pub(super) fn archive_scope(target: &Target) -> Result<TrustedStoreScope, ApiError> {
    scope_of(target, &target.container, &target.prefix)
}

/// The C4 evidence store's scope (amendment 3 P4), from the transfer and D9
/// verbs' `--evidence-target-file`: the target's one container, where the
/// run actor retains the C4 packets create-only, and its prefix. A target
/// that also names a coordination container is refused: the evidence store
/// is one container.
pub(super) fn evidence_scope(target: &Target) -> Result<TrustedStoreScope, ApiError> {
    if target.coordination_container.is_some() {
        return Err(invalid_target(
            "the evidence target names one container, without a coordination container".into(),
        ));
    }
    scope_of(target, &target.container, &target.prefix)
}

/// The operations' scope: the control target's coordination container and
/// the root `{operations_prefix}/` that every operation record, and the D9
/// acceptance, is named under. The records sit under the control target's
/// prefix (`Deployments::connect`).
pub(super) fn operations_scope(
    control: &Target,
    operations_prefix: &str,
) -> Result<TrustedStoreScope, ApiError> {
    if !operations_prefix.starts_with(&control.prefix) || operations_prefix.ends_with('/') {
        return Err(invalid_target(
            "the operation records are not under the control target's prefix".into(),
        ));
    }
    let container = control
        .coordination_container
        .as_deref()
        .unwrap_or(&control.container);
    scope_of(control, container, &format!("{operations_prefix}/"))
}

/// The archive target's digest: the SHA-256 of the file's exact bytes.
pub(super) fn archive_target_digest(bytes: &[u8]) -> ArchiveTargetDigest {
    ArchiveTargetDigest {
        protocol: ArchiveTargetSha256::Only,
        value: sha256_hex(bytes),
    }
}

/// What the verb has authenticated before it renders the binding: the
/// authority record's identity, the tenant whose WP-B1 chain verified, both
/// targets, the authority target file's exact bytes and the operation
/// records' prefix.
pub(super) struct Authenticated<'a> {
    pub installation_id: &'a str,
    pub scope_id: &'a str,
    pub lineage: &'a str,
    pub tenant_id: &'a str,
    pub authority: &'a Target,
    pub authority_bytes: &'a [u8],
    pub control: &'a Target,
    pub operations_prefix: &'a str,
}

/// The first line's value. The digest's bytes must be the authority
/// target's: they parse to exactly that target.
pub(super) fn product_binding(input: &Authenticated<'_>) -> Result<ProductBinding, ApiError> {
    if serde_json::from_slice::<Target>(input.authority_bytes)
        .ok()
        .as_ref()
        != Some(input.authority)
    {
        return Err(invalid_target(
            "the authority target file's bytes are not the target the scopes name".into(),
        ));
    }
    Ok(ProductBinding {
        schema: ProductBindingSchema::Only,
        scope: Scope {
            installation_id: input.installation_id.to_owned(),
            scope_id: input.scope_id.to_owned(),
            tenant_id: input.tenant_id.to_owned(),
            lineage: input.lineage.to_owned(),
            authority: authority_scope(input.authority)?,
            operations: operations_scope(input.control, input.operations_prefix)?,
        },
        archive: archive_scope(input.authority)?,
        archive_target_digest: archive_target_digest(input.authority_bytes),
    })
}

fn product_object<S>(
    schema: S,
    tenant_id: &str,
    name: &str,
    etag: &str,
    bytes: &[u8],
) -> ProductObject<S> {
    ProductObject {
        schema,
        tenant_id: tenant_id.to_owned(),
        name: name.to_owned(),
        etag: etag.to_owned(),
        raw_sha256: sha256_hex(bytes),
        byte_length: bytes.len() as u64,
        bytes_base64: BASE64_STANDARD.encode(bytes),
    }
}

/// The second line's value, from the authorization object's exact bytes.
pub(super) fn seed_authorization(
    tenant_id: &str,
    name: &str,
    etag: &str,
    bytes: &[u8],
) -> SeedAuthorization {
    product_object(SeedAuthorizationSchema::Only, tenant_id, name, etag, bytes)
}

/// The third line's value, from the chain's `seed-intent.json` exact bytes.
pub(super) fn seed_intent(tenant_id: &str, name: &str, etag: &str, bytes: &[u8]) -> SeedIntent {
    product_object(SeedIntentSchema::Only, tenant_id, name, etag, bytes)
}

/// The fourth line's value, from the chain's `seed-receipt.json` exact
/// bytes.
pub(super) fn seed_receipt(tenant_id: &str, name: &str, etag: &str, bytes: &[u8]) -> SeedReceipt {
    product_object(SeedReceiptSchema::Only, tenant_id, name, etag, bytes)
}

/// The live packet's grammar for an operation or attempt ID:
/// `[A-Za-z0-9._-]{1,128}`.
pub(super) fn stage_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A stage's fence as `work --suffix-fence` takes it: a positive safe
/// integer in decimal digits with no sign and no leading zero, as
/// `transfer-stage` prints it.
pub(super) fn stage_fence(value: &str) -> Option<u64> {
    let digits = (1..=16).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_digit())
        && !value.starts_with('0');
    digits
        .then(|| value.parse().ok())
        .flatten()
        .filter(|fence| (1..=MAX_SAFE_INTEGER).contains(fence))
}

/// `transfer-stage`'s value: the stage the next `work` run for
/// `operation_id` claims, with attempt `attempt_id` at `fence`, and the
/// reservation claim object `name`, read with ETag `etag` as `bytes`. The
/// IDs must be in the live packet's grammar, and the fence a positive safe
/// integer.
pub(super) fn transfer_stage(
    tenant_id: &str,
    operation_id: &str,
    attempt_id: &str,
    fence: u64,
    name: &str,
    etag: &str,
    bytes: &[u8],
) -> Result<TransferStage, ApiError> {
    if !stage_id(operation_id) || !stage_id(attempt_id) || !(1..=MAX_SAFE_INTEGER).contains(&fence)
    {
        return Err(unencodable());
    }
    let object = product_object((), tenant_id, name, etag, bytes);
    Ok(TransferStage {
        schema: C4StageSchema::Only,
        tenant_id: object.tenant_id,
        operation_id: operation_id.to_owned(),
        attempt_id: attempt_id.to_owned(),
        fence,
        name: object.name,
        etag: object.etag,
        raw_sha256: object.raw_sha256,
        byte_length: object.byte_length,
        bytes_base64: object.bytes_base64,
    })
}

fn unencodable() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "campaign_binding_unencodable",
        "the value does not fit its frozen one-line wire",
    )
}

/// One output line: `marker`, one space, and `value` in JCS form. This
/// crate's `serde_json` map is ordered (no `preserve_order`), so a `Value`
/// serializes with its keys in byte order, which is JCS's order for ASCII
/// keys. With printable-ASCII text and safe integers, that is RFC 8785's
/// form. Anything else is refused rather than printed.
pub(super) fn line<T: Serialize>(marker: &str, value: &T) -> Result<String, ApiError> {
    let value = serde_json::to_value(value).map_err(|_| unencodable())?;
    let json = serde_json::to_string(&value).map_err(|_| unencodable())?;
    let line = format!("{marker} {json}");
    if line.len() > MAX_LINE || !line.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
        return Err(unencodable());
    }
    Ok(line)
}

/// Writes `value`'s [`line`] under `marker` to `out`, with its newline,
/// and flushes it (decision 41 amendment A's lines).
pub(super) fn write_line<T: Serialize>(
    out: &mut dyn std::io::Write,
    marker: &str,
    value: &T,
) -> Result<(), ApiError> {
    let text = line(marker, value)?;
    out.write_all(format!("{text}\n").as_bytes())
        .and_then(|()| out.flush())
        .map_err(crate::server::internal)
}

/// The verb (frozen by item 0 amendment 2; amendment 3 adds the third and
/// fourth lines). The control target and the authority target are the
/// files the CLI was given. `operations` holds the operation records beside
/// the control state. `out` receives the four lines.
///
/// In this order, and nothing is written unless every step succeeds:
/// 1. read both target files;
/// 2. connect to the authority;
/// 3. read the authority target again, requiring the same bytes;
/// 4. read the authority record, which must have the disposable-v1 profile;
/// 5. verify `--tenant`'s chain against that record and the bytes;
/// 6. read the authorization object, and the chain's `seed-intent.json`
///    and `seed-receipt.json`, each by its name, ETag and SHA-256;
/// 7. render the four lines, then write them in order.
///
/// Read-only: it writes no object, and authorizes nothing. B re-reads and
/// re-verifies every printed object itself.
pub(super) fn campaign_binding(
    operations: &Operations,
    control_target: &Path,
    authority_target: &Path,
    authority_key: Option<&Path>,
    tenant: &str,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    let read = |path: &Path, which: &str| {
        crate::server::backup_policy::read_limited(path)
            .ok()
            .flatten()
            .ok_or_else(|| invalid_target(format!("the {which} target file could not be read")))
    };
    let control_bytes = read(control_target, "control")?;
    let authority_bytes = read(authority_target, "authority")?;
    let sets = crate::server::cloud_recovery::connect_explicit(authority_target, authority_key)
        .map_err(|error| ApiError::new(StatusCode::BAD_GATEWAY, error.code, error.message))?;
    if read(authority_target, "authority")? != authority_bytes {
        return Err(invalid_target(
            "the authority target file changed while connecting".into(),
        ));
    }
    render(
        operations,
        &control_bytes,
        &authority_bytes,
        &sets,
        tenant,
        out,
    )
}

/// The second line's object names the third's and fourth's: WP-B1's
/// authorization records the exact references of the chain's
/// `seed-intent.json` and `seed-receipt.json`, which
/// `load_no_readers_authorization` checked against the objects themselves.
#[derive(Deserialize)]
struct ChainRefs {
    seed_intent: ObjectRef,
    seed_receipt: ObjectRef,
}

/// WP-B1 bounds every chain object at 64 KiB, so a larger one has changed.
const MAX_CHAIN_OBJECT: u64 = 64 * 1024;

/// Steps 4-7 over the connected authority `sets`, given both target files'
/// bytes: the verb's testable core.
fn render(
    operations: &Operations,
    control_bytes: &[u8],
    authority_bytes: &[u8],
    sets: &Sets,
    tenant: &str,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    use super::seed::no_readers_authorization::{
        self as wp_b1, ResolvedSeedOrigin, load_no_readers_authorization,
    };
    use crate::server::authority::{AuthorityStore, WriterProfile};

    let parse = |bytes: &[u8], which: &str| {
        serde_json::from_slice::<Target>(bytes)
            .map_err(|_| invalid_target(format!("the {which} target file is not a target")))
    };
    let control = parse(control_bytes, "control")?;
    let authority = parse(authority_bytes, "authority")?;
    let (store, prefix) = sets.coordination();
    let record = AuthorityStore::new(store.clone(), prefix).read()?.record;
    if record.writer_profile != Some(WriterProfile::DisposableV1) {
        return Err(super::conflict(
            "profile_unsupported",
            "only a disposable-v1 authority has a DD-009 campaign binding",
        ));
    }
    let verified = load_no_readers_authorization(&ResolvedSeedOrigin::from_transfer(
        sets,
        tenant,
        &record.installation_id,
        &record.scope_id,
        &record.lineage,
        authority_bytes,
    ))
    .map_err(wp_b1::api)?;
    let authorization = read_exact(store.as_ref(), verified.reference())?;
    let chain: ChainRefs = serde_json::from_slice(&authorization)
        .map_err(|_| wp_b1::api(wp_b1::AuthorizationError::Refused(wp_b1::Code::Schema)))?;
    let intent = read_exact(store.as_ref(), &chain.seed_intent)?;
    let receipt = read_exact(store.as_ref(), &chain.seed_receipt)?;
    let binding = product_binding(&Authenticated {
        installation_id: &record.installation_id,
        scope_id: &record.scope_id,
        lineage: &record.lineage,
        tenant_id: tenant,
        authority: &authority,
        authority_bytes,
        control: &control,
        operations_prefix: &operations.prefix,
    })?;
    let reference = verified.reference();
    let lines = [
        line(BINDING_MARKER, &binding)?,
        line(
            AUTHORIZATION_MARKER,
            &seed_authorization(tenant, &reference.name, &reference.etag, &authorization),
        )?,
        line(
            SEED_INTENT_MARKER,
            &seed_intent(
                tenant,
                &chain.seed_intent.name,
                &chain.seed_intent.etag,
                &intent,
            ),
        )?,
        line(
            SEED_RECEIPT_MARKER,
            &seed_receipt(
                tenant,
                &chain.seed_receipt.name,
                &chain.seed_receipt.etag,
                &receipt,
            ),
        )?,
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(crate::server::internal)?;
    Ok(serde_json::json!({
        "tenant_id": tenant,
        "installation_id": record.installation_id,
        "scope_id": record.scope_id,
        "lineage": record.lineage,
        "lines": [BINDING_MARKER, AUTHORIZATION_MARKER, SEED_INTENT_MARKER, SEED_RECEIPT_MARKER],
    }))
}

/// The bytes of the object `reference` names, which must still have its
/// SHA-256 and ETag. One that changed or vanished since the chain verified
/// is WP-B1's `Changed`, and an unconfirmed read its `Unreadable`: both
/// 503, retried. A refused read is its `Store`.
fn read_exact(store: &dyn ObjectStore, reference: &ObjectRef) -> Result<Vec<u8>, ApiError> {
    use super::seed::no_readers_authorization::{self as wp_b1, AuthorizationError, Pending};
    use crate::server::cloud_backup::StoreError;

    let changed = || wp_b1::api(AuthorizationError::Pending(Pending::Changed));
    let blob = match store.get(&reference.name, MAX_CHAIN_OBJECT) {
        Ok(blob) => blob,
        Err(StoreError::NotFound | StoreError::TooLarge) => return Err(changed()),
        Err(StoreError::Unknown(_)) => {
            return Err(wp_b1::api(AuthorizationError::Pending(Pending::Unreadable)));
        }
        Err(StoreError::Conflict | StoreError::Failed(_)) => {
            return Err(wp_b1::api(AuthorizationError::Refused(wp_b1::Code::Store)));
        }
    };
    if blob.etag != reference.etag || sha256_hex(&blob.bytes) != reference.sha256 {
        return Err(changed());
    }
    Ok(blob.bytes)
}

/// `transfer-stage` (item 0 amendment 3 P3): the one
/// `vlite.dd009-c4-stage/1` line for the transfer `operation`, whose
/// target's authority is `authority`, with `attempt` as the attempt the
/// next `work` run claims: the operation, the attempt, the fence that
/// claim takes, and the reservation claim T ran under, byte for byte
/// (`transfer::suffix_stage`). Read-only: it writes no object, and nothing
/// is printed unless every read succeeds.
pub(super) fn transfer_stage_verb(
    ops: &Operations,
    objects: &Objects,
    authority: &super::transfer::Authority,
    operation: &str,
    attempt: &str,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    if !super::is_hex(operation, 32) {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "operation_not_found",
            "no such operation",
        ));
    }
    let intent = ops.load(operation)?.intent;
    let stage = super::transfer::suffix_stage(ops, objects, authority, &intent)?;
    let value = transfer_stage(
        &intent.tenant_id,
        operation,
        attempt,
        stage.fence,
        &stage.name,
        &stage.etag,
        &stage.bytes,
    )?;
    let text = format!("{}\n", line(C4_STAGE_MARKER, &value)?);
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(crate::server::internal)?;
    Ok(serde_json::json!({
        "operation_id": operation,
        "attempt_id": attempt,
        "fence": stage.fence,
        "reservation": stage.name,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{cloud_backup::fake::Memory, failover::operations::phase_two::lifecycle};
    use std::sync::Arc;

    const TENANT: &str = "11111111111111111111111111111111";

    fn target(json: &str) -> Target {
        serde_json::from_str(json).unwrap()
    }

    const MANAGED: &str = r#"{"account":"vhas8run","container":"s8-data","coordination_container":"s8-authority","prefix":"seed/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;
    const CONTROL: &str = r#"{"account":"vhas8run","container":"s8-control-data","coordination_container":"s8-control","prefix":"control/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;

    fn binding() -> ProductBinding {
        let (authority, control) = (target(MANAGED), target(CONTROL));
        product_binding(&Authenticated {
            installation_id: "installation",
            scope_id: "scope",
            lineage: "0123456789abcdef",
            tenant_id: TENANT,
            authority: &authority,
            authority_bytes: MANAGED.as_bytes(),
            control: &control,
            operations_prefix: "control/tenant-operations",
        })
        .unwrap()
    }

    /// The authority scope names the store the transfer verbs bind, the
    /// archive its data container, and the endpoint is decision 23(a)'s
    /// canonical form, for a managed-identity and an emulator target.
    #[test]
    fn amendment2_store_scopes_are_the_transfer_store_ids() {
        for (json, endpoint) in [
            (MANAGED, "https://vhas8run.blob.core.windows.net"),
            (
                r#"{"account":"devstoreaccount1","container":"data","coordination_container":"meta","prefix":"seed/","endpoint":"HTTP://LocalHost:10000/devstoreaccount1/","auth":"emulator_shared_key"}"#,
                "http://localhost:10000/devstoreaccount1",
            ),
        ] {
            let target = target(json);
            let authority = authority_scope(&target).unwrap();
            let archive = archive_scope(&target).unwrap();
            assert_eq!(
                format!("{}/{}", authority.endpoint, authority.container),
                lifecycle::store_id(&target).unwrap()
            );
            assert_eq!(authority.endpoint, endpoint);
            assert_eq!(
                (authority.container.as_str(), authority.prefix.as_str()),
                (target.coordination_container.as_deref().unwrap(), "seed/")
            );
            assert_eq!(
                (archive.container.as_str(), archive.prefix.as_str()),
                (target.container.as_str(), "seed/")
            );
            assert_eq!(
                (archive.endpoint.as_str(), archive.account.as_str()),
                (endpoint, target.account.as_str())
            );
        }
        let shared = target(
            r#"{"account":"vhas8run","container":"s8-data","prefix":"seed/","auth":"managed_identity"}"#,
        );
        assert_eq!(
            authority_scope(&shared).unwrap(),
            archive_scope(&shared).unwrap()
        );
        for json in [
            r#"{"account":"vhas8run","container":"s8-data","prefix":"seed","auth":"managed_identity"}"#,
            r#"{"account":"devstoreaccount1","container":"data","prefix":"seed/","endpoint":"http://127.0.0.1:10000/devstoreaccount1\\","auth":"emulator_shared_key"}"#,
        ] {
            let error = authority_scope(&target(json)).unwrap_err();
            assert_eq!(error.code, "invalid_target", "{json}");
        }
    }

    /// The operations scope's prefix is the root every operation record is
    /// named under.
    #[test]
    fn amendment2_operations_scope_is_the_operation_records_root() {
        let control = target(CONTROL);
        let scope = operations_scope(&control, "control/tenant-operations").unwrap();
        assert_eq!(scope.prefix, "control/tenant-operations/");
        assert_eq!(scope.container, "s8-control");
        let operations = Operations::new(Arc::new(Memory::default()), "control/tenant-operations");
        assert!(
            operations
                .name(&"0".repeat(32), "intent.json")
                .starts_with(&scope.prefix)
        );
        for prefix in ["other/tenant-operations", "control/tenant-operations/"] {
            assert!(operations_scope(&control, prefix).is_err(), "{prefix}");
        }
    }

    /// The digest is over the exact bytes: an equal target written
    /// differently is another digest, and the bytes must be the target's.
    #[test]
    fn amendment2_the_archive_target_digest_is_the_exact_bytes() {
        let spaced = MANAGED.replace(',', ", ");
        assert_eq!(target(&spaced), target(MANAGED));
        assert_ne!(
            archive_target_digest(spaced.as_bytes()),
            archive_target_digest(MANAGED.as_bytes())
        );
        assert_eq!(
            binding().archive_target_digest.value,
            sha256_hex(MANAGED.as_bytes())
        );
        let (authority, control) = (target(MANAGED), target(CONTROL));
        let error = product_binding(&Authenticated {
            installation_id: "installation",
            scope_id: "scope",
            lineage: "0123456789abcdef",
            tenant_id: TENANT,
            authority: &authority,
            authority_bytes: CONTROL.as_bytes(),
            control: &control,
            operations_prefix: "control/tenant-operations",
        })
        .unwrap_err();
        assert_eq!(error.code, "invalid_target");
    }

    /// Each output is one printable-ASCII line, `<marker> <JCS JSON>`: the
    /// frozen wire, as the harness reads it.
    #[test]
    fn amendment2_the_two_lines_are_frozen() {
        let first = line(BINDING_MARKER, &binding()).unwrap();
        assert_eq!(
            first,
            concat!(
                "vlite.dd009-product-binding/1 ",
                r#"{"archive":{"account":"vhas8run","container":"s8-data","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"#,
                r#""archive_target_digest":{"protocol":"vlite.archive-target-sha256/1","value":"#,
                r#""2b7cea3d1053aafae79f7368e6c7a4e651104616f90f2c3696db660a488e7533"},"#,
                r#""schema":"vlite.dd009-product-binding/1","#,
                r#""scope":{"authority":{"account":"vhas8run","container":"s8-authority","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"seed/","resolver_id":"vlite.trusted-store/1"},"#,
                r#""installation_id":"installation","lineage":"0123456789abcdef","#,
                r#""operations":{"account":"vhas8run","container":"s8-control","endpoint":"https://vhas8run.blob.core.windows.net","prefix":"control/tenant-operations/","resolver_id":"vlite.trusted-store/1"},"#,
                r#""scope_id":"scope","tenant_id":"11111111111111111111111111111111"}}"#,
            )
        );
        let bytes = br#"{"schema":"vlite.seed-no-readers-authorization/1"}"#;
        let name = format!("seed/seed-origins/v1/{TENANT}/no-readers-authorization.json");
        let second = line(
            AUTHORIZATION_MARKER,
            &seed_authorization(TENANT, &name, "\"0x8DD0000000000001\"", bytes),
        )
        .unwrap();
        assert_eq!(
            second,
            format!(
                concat!(
                    "vlite.dd009-seed-authorization/1 ",
                    r#"{{"byte_length":{},"bytes_base64":"{}","etag":"\"0x8DD0000000000001\"","name":"{}","#,
                    r#""raw_sha256":"{}","schema":"vlite.dd009-seed-authorization/1","tenant_id":"{}"}}"#,
                ),
                bytes.len(),
                BASE64_STANDARD.encode(bytes),
                name,
                sha256_hex(bytes),
                TENANT,
            )
        );
        for (line, marker) in [(&first, BINDING_MARKER), (&second, AUTHORIZATION_MARKER)] {
            let json = line.strip_prefix(&format!("{marker} ")).unwrap();
            let value: Value = serde_json::from_str(json).unwrap();
            assert_eq!(serde_json::to_string(&value).unwrap(), json);
            assert_eq!(value["schema"], marker);
        }
        let parsed: ProductBinding =
            serde_json::from_str(first.strip_prefix(&format!("{BINDING_MARKER} ")).unwrap())
                .unwrap();
        assert_eq!(parsed, binding());
        let decoded = BASE64_STANDARD
            .decode(
                serde_json::from_str::<SeedAuthorization>(
                    second
                        .strip_prefix(&format!("{AUTHORIZATION_MARKER} "))
                        .unwrap(),
                )
                .unwrap()
                .bytes_base64,
            )
            .unwrap();
        assert_eq!(decoded, bytes);
    }

    /// Text that is not printable ASCII, or a line over the bound, is
    /// refused rather than printed.
    #[test]
    fn amendment2_a_line_is_printable_ascii_and_bounded() {
        let mut binding = binding();
        binding.scope.installation_id = "installation\u{e9}".into();
        assert_eq!(
            line(BINDING_MARKER, &binding).unwrap_err().code,
            "campaign_binding_unencodable"
        );
        let bytes = vec![b'a'; MAX_LINE];
        let authorization = seed_authorization(TENANT, "name", "etag", &bytes);
        assert_eq!(
            line(AUTHORIZATION_MARKER, &authorization).unwrap_err().code,
            "campaign_binding_unencodable"
        );
    }

    /// Step 1: the verb reads both target files before anything else. A
    /// file it cannot read refuses `invalid_target`, 400, before any store
    /// is connected, and nothing is written. Connecting first would refuse
    /// 502 instead: the missing authority target's `invalid_target`, or
    /// the missing key file's `invalid_shared_key`.
    #[test]
    fn e7_the_verb_reads_both_target_files_first() {
        let operations = Operations::new(Arc::new(Memory::default()), "control/tenant-operations");
        let dir = tempfile::tempdir().unwrap();
        let present = dir.path().join("present.json");
        std::fs::write(&present, MANAGED).unwrap();
        let missing = dir.path().join("missing.json");
        let key = dir.path().join("missing-key");
        for (control, authority) in [(&missing, &present), (&present, &missing)] {
            let mut out = Vec::new();
            let error = campaign_binding(
                &operations,
                control,
                authority,
                Some(&key),
                TENANT,
                &mut out,
            )
            .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::BAD_REQUEST, "invalid_target"),
                "{control:?} {authority:?}"
            );
            assert!(out.is_empty());
        }
    }

    const SEED_ID: &str = "0123456789abcdef0123456789abcdef";

    /// WP-B1's approved ABSENT genesis of `TENANT` over fake stores,
    /// published with the managed authority target's exact bytes, and the
    /// operation records beside the control state.
    struct Seeded {
        _staging: tempfile::TempDir,
        meta: Arc<Memory>,
        sets: Sets,
        lineage: String,
        operations: Operations,
    }

    impl Seeded {
        fn new() -> Self {
            use super::super::seed::{
                Encryption, SeedConfig, bootstrap::Publish,
                no_readers_authorization::approved_publish,
            };
            use crate::server::{
                authority::AuthorityStore,
                cloud_backup::fake::policy_capture,
                tenant_provisioning::{AbsentSeedApproval, guard::Guards},
            };
            let meta = Arc::new(Memory::default());
            let staging = tempfile::tempdir().unwrap();
            let authority = AuthorityStore::new(meta.clone(), "seed/".into());
            let sets = Sets::new(
                meta.clone(),
                Arc::new(Memory::default()),
                false,
                "seed/".into(),
            );
            approved_publish(
                &Publish {
                    authority: &authority,
                    sets: &sets,
                    guards: &Guards::new(meta.clone(), "seed/"),
                    policy: &policy_capture(),
                    installation: "installation",
                    scope: "scope",
                    staging: staging.path(),
                    seed_id: SEED_ID,
                    config: &SeedConfig::new(3, Encryption::None, br#"{"mode":"empty"}"#).unwrap(),
                },
                &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
                MANAGED.as_bytes(),
            )
            .unwrap();
            let lineage = authority.read().unwrap().record.lineage;
            Self {
                _staging: staging,
                meta,
                sets,
                lineage,
                operations: Operations::new(
                    Arc::new(Memory::default()),
                    "control/tenant-operations",
                ),
            }
        }

        /// The verb's core over this authority, with `authority_bytes` as
        /// its target file and `tenant` as `--tenant`: its result and output.
        fn render(
            &self,
            authority_bytes: &[u8],
            tenant: &str,
        ) -> (Result<Value, ApiError>, Vec<u8>) {
            let mut out = Vec::new();
            let result = render(
                &self.operations,
                CONTROL.as_bytes(),
                authority_bytes,
                &self.sets,
                tenant,
                &mut out,
            );
            (result, out)
        }

        /// The chain's object `leaf`: its name, exact bytes and ETag.
        fn object(&self, leaf: &str) -> (String, Vec<u8>, String) {
            let name = format!("seed/seed-origins/v1/{TENANT}/{leaf}");
            let blob = self.meta.get(&name, 1 << 20).unwrap();
            (name, blob.bytes, blob.etag)
        }
    }

    /// Steps 4-7: the four lines, in order, name the record's identity and
    /// the verified chain's own authorization, intent and receipt objects,
    /// by name, ETag and exact bytes.
    #[test]
    fn e7_the_verb_prints_the_verified_chains_four_lines() {
        let seeded = Seeded::new();
        let (result, out) = seeded.render(MANAGED.as_bytes(), TENANT);
        result.unwrap();
        let (authority, control) = (target(MANAGED), target(CONTROL));
        let binding = product_binding(&Authenticated {
            installation_id: "installation",
            scope_id: "scope",
            lineage: &seeded.lineage,
            tenant_id: TENANT,
            authority: &authority,
            authority_bytes: MANAGED.as_bytes(),
            control: &control,
            operations_prefix: "control/tenant-operations",
        })
        .unwrap();
        let (authorization, intent, receipt) = (
            seeded.object("no-readers-authorization.json"),
            seeded.object("seed-intent.json"),
            seeded.object("seed-receipt.json"),
        );
        let expected = [
            line(BINDING_MARKER, &binding).unwrap(),
            line(
                AUTHORIZATION_MARKER,
                &seed_authorization(TENANT, &authorization.0, &authorization.2, &authorization.1),
            )
            .unwrap(),
            line(
                SEED_INTENT_MARKER,
                &seed_intent(TENANT, &intent.0, &intent.2, &intent.1),
            )
            .unwrap(),
            line(
                SEED_RECEIPT_MARKER,
                &seed_receipt(TENANT, &receipt.0, &receipt.2, &receipt.1),
            )
            .unwrap(),
        ]
        .map(|line| line + "\n")
        .concat();
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }

    /// A chain that does not verify prints nothing: another tenant's, which
    /// does not exist, or the chain read with other authority target bytes
    /// than the ones it names (an equal target, written differently).
    #[test]
    fn e7_the_verb_refuses_an_unverified_chain_and_prints_nothing() {
        let seeded = Seeded::new();
        let spaced = MANAGED.replace(',', ", ");
        for (authority_bytes, tenant) in [
            (MANAGED.as_bytes(), "22222222222222222222222222222222"),
            (spaced.as_bytes(), TENANT),
        ] {
            let (result, out) = seeded.render(authority_bytes, tenant);
            assert_eq!(
                result.unwrap_err().code,
                "seed_publish_receipt_mismatch",
                "{tenant}"
            );
            assert!(out.is_empty());
        }
    }

    /// Step 4: only a disposable-v1 authority has a campaign binding; any
    /// other refuses before its seed chain is read.
    #[test]
    fn e7_the_verb_names_only_a_disposable_v1_authority() {
        let meta = Arc::new(Memory::default());
        crate::server::authority::AuthorityStore::new(meta.clone(), "seed/".into())
            .create_profiled("installation", "scope", "0123456789abcdef", None)
            .unwrap();
        let sets = Sets::new(meta, Arc::new(Memory::default()), false, "seed/".into());
        let operations = Operations::new(Arc::new(Memory::default()), "control/tenant-operations");
        let mut out = Vec::new();
        let error = render(
            &operations,
            CONTROL.as_bytes(),
            MANAGED.as_bytes(),
            &sets,
            TENANT,
            &mut out,
        )
        .unwrap_err();
        assert_eq!(error.code, "profile_unsupported");
        assert!(out.is_empty());
    }

    /// Step 6: each object is read by its name and must still have its
    /// SHA-256 and ETag. One that changed or vanished after the chain
    /// verified is WP-B1's `Changed`: 503, retried, never printed. An
    /// unconfirmed read is its `Unreadable`, also 503; a refused read is
    /// its `Store`, 502.
    #[test]
    fn e7_each_product_object_is_read_by_its_digest_and_etag() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let seeded = Seeded::new();
        let (name, bytes, etag) = seeded.object("seed-intent.json");
        let exact = ObjectRef {
            name: name.clone(),
            sha256: sha256_hex(&bytes),
            etag,
        };
        assert_eq!(read_exact(seeded.meta.as_ref(), &exact).unwrap(), bytes);
        for stale in [
            ObjectRef {
                sha256: sha256_hex(b"other"),
                ..exact.clone()
            },
            ObjectRef {
                etag: "\"other\"".into(),
                ..exact.clone()
            },
            ObjectRef {
                name: format!("{name}.absent"),
                ..exact.clone()
            },
        ] {
            assert_eq!(
                read_exact(seeded.meta.as_ref(), &stale).unwrap_err().code,
                "cloud_store_unavailable",
                "{stale:?}"
            );
        }
        for (fault, code) in [
            (Fault::Before, "cloud_store_unavailable"),
            (Fault::Refuse, "cloud_store_failed"),
        ] {
            seeded.meta.fault(Op::Get, &name, fault, 0, 1);
            assert_eq!(
                read_exact(seeded.meta.as_ref(), &exact).unwrap_err().code,
                code,
                "{fault:?}"
            );
        }
        assert_eq!(read_exact(seeded.meta.as_ref(), &exact).unwrap(), bytes);
    }

    /// Step 7: the lines are written only after every read. Here the chain
    /// verifies, and then the verb's own last read, of `seed-receipt.json`,
    /// is not confirmed: 503, and nothing is printed. WP-B1 reads the
    /// receipt twice and the verb once more; the first world pins that
    /// count, so the fault in the second lands on the verb's read.
    #[test]
    fn e7_a_read_that_fails_after_the_chain_verified_prints_nothing() {
        use crate::server::cloud_backup::{
            StoreError,
            fake::{Fault, Op},
        };
        let pinned = Seeded::new();
        let (name, _, _) = pinned.object("seed-receipt.json");
        pinned.meta.fault(Op::Get, &name, Fault::Before, 3, 1);
        let (result, out) = pinned.render(MANAGED.as_bytes(), TENANT);
        result.unwrap();
        assert_eq!(String::from_utf8(out).unwrap().lines().count(), 4);
        assert!(matches!(
            pinned.meta.get(&name, 1 << 20),
            Err(StoreError::Unknown(_))
        ));
        let seeded = Seeded::new();
        seeded.meta.fault(Op::Get, &name, Fault::Before, 2, 1);
        let (result, out) = seeded.render(MANAGED.as_bytes(), TENANT);
        assert_eq!(result.unwrap_err().code, "cloud_store_unavailable");
        assert!(out.is_empty());
    }

    /// Runs `change` once, just before the `nth` (from 1) Get of `name`,
    /// counting only Gets of `name`.
    fn before_get(
        memory: &Arc<Memory>,
        name: &str,
        nth: usize,
        change: impl FnOnce() + Send + 'static,
    ) {
        use crate::server::cloud_backup::fake::Op;
        if nth <= 1 {
            memory.hook(Op::Get, name, change);
            return;
        }
        let (again, needle) = (memory.clone(), name.to_owned());
        memory.hook(Op::Get, name, move || {
            before_get(&again, &needle, nth - 1, change)
        });
    }

    /// Step 6, through the verb: after WP-B1's last read of each printed
    /// object, the verb reads it once more, by its digest and ETag. The
    /// first world pins each object's read count, WP-B1's and then the
    /// verb's own. Then, in a fresh world each time, the object changes
    /// just before the verb's read: other bytes, the same bytes under a
    /// new ETag, or removed. Each is WP-B1's `Changed`: 503, and nothing
    /// is printed. A read by name alone would print the changed bytes or
    /// the stale ETag.
    #[test]
    fn e7_render_reads_each_printed_object_again_by_its_digest_and_etag() {
        use crate::server::cloud_backup::{
            StoreError,
            fake::{Fault, Op},
        };
        let leaves = [
            ("no-readers-authorization.json", 4),
            ("seed-intent.json", 3),
            ("seed-receipt.json", 3),
        ];
        let name = |leaf: &str| format!("seed/seed-origins/v1/{TENANT}/{leaf}");
        let pinned = Seeded::new();
        for (leaf, reads) in leaves {
            pinned
                .meta
                .fault(Op::Get, &name(leaf), Fault::Before, reads, 1);
        }
        let (result, out) = pinned.render(MANAGED.as_bytes(), TENANT);
        result.unwrap();
        assert_eq!(String::from_utf8(out).unwrap().lines().count(), 4);
        for (leaf, _) in leaves {
            assert!(
                matches!(
                    pinned.meta.get(&name(leaf), 1 << 20),
                    Err(StoreError::Unknown(_))
                ),
                "{leaf}: the verb's read is its last"
            );
        }
        for (leaf, reads) in leaves {
            for change in ["other bytes", "a new ETag", "removed"] {
                let seeded = Seeded::new();
                let (target, bytes, _) = seeded.object(leaf);
                let memory = seeded.meta.clone();
                let object = target.clone();
                before_get(&seeded.meta, &target, reads, move || match change {
                    "other bytes" => memory.set_raw(&object, b"{}"),
                    "a new ETag" => memory.set_raw(&object, &bytes),
                    _ => memory.remove(&object),
                });
                let (result, out) = seeded.render(MANAGED.as_bytes(), TENANT);
                let error = result.unwrap_err();
                assert_eq!(
                    (error.status, error.code),
                    (StatusCode::SERVICE_UNAVAILABLE, "cloud_store_unavailable"),
                    "{leaf}: {change}"
                );
                assert!(out.is_empty(), "{leaf}: {change}");
            }
        }
    }

    /// The CLI verb takes the tenant and the authority target, beside the
    /// flags every verb takes, and refuses anything else before the admin
    /// directory or any store is touched.
    #[test]
    fn amendment2_the_cli_verb_takes_the_tenant_and_the_authority_target() {
        let args = |values: &[&str]| {
            values
                .iter()
                .chain(&[
                    "--target-file",
                    "missing-target.json",
                    "--object",
                    "control/state.json",
                    "--admin-dir",
                    "missing-admin",
                ])
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };
        let rows: [(&[&str], &str); 5] = [
            (
                &["campaign-binding", "--tenant", TENANT],
                "--authority-target-file is required",
            ),
            (
                &["campaign-binding", "--authority-target-file", "t.json"],
                "--tenant is required",
            ),
            (
                &[
                    "campaign-binding",
                    "--tenant",
                    TENANT,
                    "--authority-shared-key-file",
                    "key",
                ],
                "--authority-shared-key-file needs --authority-target-file",
            ),
            (
                &[
                    "campaign-binding",
                    "--tenant",
                    TENANT,
                    "--authority-target-file",
                    "t.json",
                    "--operation",
                    "0",
                ],
                "is not an option of this command",
            ),
            (
                &[
                    "campaign-binding",
                    "--tenant",
                    TENANT,
                    "--authority-target-file",
                    "t.json",
                ],
                "--admin-dir must be an existing admin directory",
            ),
        ];
        for (refused, detail) in rows {
            let error = super::super::tenant_deployment_command(&args(refused)).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments") && error.contains(detail),
                "{refused:?}: {error}"
            );
        }
    }

    const EVIDENCE: &str = r#"{"account":"vhas8evid","container":"s8-evidence","prefix":"c4/","auth":"managed_identity","client_id":"00000000-0000-0000-0000-0000000000c1"}"#;

    /// Amendment 3 P4: the evidence scope is the evidence target's one
    /// container and its prefix, through the same resolver. A target that
    /// also names a coordination container, or that `Target::validate`
    /// refuses, is refused.
    #[test]
    fn amendment3_the_evidence_scope_is_one_container() {
        assert_eq!(
            evidence_scope(&target(EVIDENCE)).unwrap(),
            TrustedStoreScope {
                resolver_id: TrustedStoreResolver::Only,
                endpoint: "https://vhas8evid.blob.core.windows.net".into(),
                account: "vhas8evid".into(),
                container: "s8-evidence".into(),
                prefix: "c4/".into(),
            }
        );
        for json in [
            MANAGED,
            r#"{"account":"vhas8evid","container":"s8-evidence","prefix":"c4","auth":"managed_identity"}"#,
        ] {
            let error = evidence_scope(&target(json)).unwrap_err();
            assert_eq!(error.code, "invalid_target", "{json}");
        }
    }

    /// Amendment 3 P3: the seed intent and receipt lines are the seed
    /// authorization line's shape under their own markers. The
    /// transfer-stage line is the reservation object's fields plus the
    /// operation, attempt and fence. The golden lines are the frozen wire;
    /// every schema is closed and every object denies unknown fields.
    #[test]
    fn amendment3_the_stage_lines_are_frozen() {
        let etag = "\"0x8DD0000000000002\"";
        let intent_name = format!("seed/seed-origins/v1/{TENANT}/seed-intent.json");
        let receipt_name = format!("seed/seed-origins/v1/{TENANT}/seed-receipt.json");
        let (intent_bytes, receipt_bytes, reservation_bytes) = (
            br#"{"seed":"intent"}"#,
            br#"{"seed":"receipt"}"#,
            br#"{"reservation":1}"#,
        );
        let intent = line(
            SEED_INTENT_MARKER,
            &seed_intent(TENANT, &intent_name, etag, intent_bytes),
        )
        .unwrap();
        assert_eq!(
            intent,
            format!(
                concat!(
                    "vlite.dd009-seed-intent/1 ",
                    r#"{{"byte_length":17,"bytes_base64":"eyJzZWVkIjoiaW50ZW50In0=","etag":"\"0x8DD0000000000002\"","#,
                    r#""name":"seed/seed-origins/v1/{0}/seed-intent.json","#,
                    r#""raw_sha256":"3d9654be9e8c4e28803cced7852796956c352029fee8b20bce2b623d9cf2500c","#,
                    r#""schema":"vlite.dd009-seed-intent/1","tenant_id":"{0}"}}"#,
                ),
                TENANT,
            )
        );
        let receipt = line(
            SEED_RECEIPT_MARKER,
            &seed_receipt(TENANT, &receipt_name, etag, receipt_bytes),
        )
        .unwrap();
        assert_eq!(
            receipt,
            format!(
                concat!(
                    "vlite.dd009-seed-receipt/1 ",
                    r#"{{"byte_length":18,"bytes_base64":"eyJzZWVkIjoicmVjZWlwdCJ9","etag":"\"0x8DD0000000000002\"","#,
                    r#""name":"seed/seed-origins/v1/{0}/seed-receipt.json","#,
                    r#""raw_sha256":"59e66f5cb4f95dabcdda7ff0585bcedaeaef9616b15e3de0a951068fb31855da","#,
                    r#""schema":"vlite.dd009-seed-receipt/1","tenant_id":"{0}"}}"#,
                ),
                TENANT,
            )
        );
        let operation = "2".repeat(32);
        let attempt = "worker-0123456789abcdef0123456789abcdef";
        let reservation_name = "control/tenant-operations/failover/reservation.json";
        let stage = transfer_stage(
            TENANT,
            &operation,
            attempt,
            3,
            reservation_name,
            etag,
            reservation_bytes,
        )
        .unwrap();
        let transfer = line(C4_STAGE_MARKER, &stage).unwrap();
        assert_eq!(
            transfer,
            format!(
                concat!(
                    "vlite.dd009-c4-stage/1 ",
                    r#"{{"attempt_id":"worker-0123456789abcdef0123456789abcdef","byte_length":17,"#,
                    r#""bytes_base64":"eyJyZXNlcnZhdGlvbiI6MX0=","etag":"\"0x8DD0000000000002\"","fence":3,"#,
                    r#""name":"control/tenant-operations/failover/reservation.json","operation_id":"{0}","#,
                    r#""raw_sha256":"a1de9716dddfe0b3cc2753f2f568654ef7b44895eca650a2a956fd86969c7142","#,
                    r#""schema":"vlite.dd009-c4-stage/1","tenant_id":"{1}"}}"#,
                ),
                operation, TENANT,
            )
        );
        let json =
            |line: &str, marker: &str| line.strip_prefix(&format!("{marker} ")).unwrap().to_owned();
        let (intent, receipt, transfer) = (
            json(&intent, SEED_INTENT_MARKER),
            json(&receipt, SEED_RECEIPT_MARKER),
            json(&transfer, C4_STAGE_MARKER),
        );
        for (json, marker) in [
            (&intent, SEED_INTENT_MARKER),
            (&receipt, SEED_RECEIPT_MARKER),
            (&transfer, C4_STAGE_MARKER),
        ] {
            let value: Value = serde_json::from_str(json).unwrap();
            assert_eq!(&serde_json::to_string(&value).unwrap(), json);
            assert_eq!(value["schema"], marker);
            let bytes = BASE64_STANDARD
                .decode(value["bytes_base64"].as_str().unwrap())
                .unwrap();
            assert_eq!(value["raw_sha256"], sha256_hex(&bytes));
            assert_eq!(value["byte_length"], bytes.len());
        }
        assert_eq!(
            serde_json::from_str::<SeedIntent>(&intent).unwrap(),
            seed_intent(TENANT, &intent_name, etag, intent_bytes)
        );
        assert_eq!(
            serde_json::from_str::<SeedReceipt>(&receipt).unwrap(),
            seed_receipt(TENANT, &receipt_name, etag, receipt_bytes)
        );
        assert_eq!(
            serde_json::from_str::<TransferStage>(&transfer).unwrap(),
            stage
        );
        let schema = |marker: &str| format!(r#""schema":"{marker}""#);
        let extra = || {
            (
                r#""schema":"#.to_owned(),
                r#""extra":0,"schema":"#.to_owned(),
            )
        };
        let intent_refused: fn(&str) -> bool =
            |json| serde_json::from_str::<SeedIntent>(json).is_err();
        let receipt_refused: fn(&str) -> bool =
            |json| serde_json::from_str::<SeedReceipt>(json).is_err();
        let transfer_refused: fn(&str) -> bool =
            |json| serde_json::from_str::<TransferStage>(json).is_err();
        for (json, refused, (from, to)) in [
            (
                &intent,
                intent_refused,
                (schema(SEED_INTENT_MARKER), schema(SEED_RECEIPT_MARKER)),
            ),
            (&intent, intent_refused, extra()),
            (
                &receipt,
                receipt_refused,
                (schema(SEED_RECEIPT_MARKER), schema(SEED_INTENT_MARKER)),
            ),
            (&receipt, receipt_refused, extra()),
            (
                &transfer,
                transfer_refused,
                (schema(C4_STAGE_MARKER), schema(SEED_INTENT_MARKER)),
            ),
            (
                &transfer,
                transfer_refused,
                (
                    r#""fence":3"#.to_owned(),
                    r#""fence":3,"reservation":{}"#.to_owned(),
                ),
            ),
        ] {
            assert!(json.contains(&from), "{from}");
            assert!(refused(&json.replacen(&from, &to, 1)), "{to}");
        }
    }

    /// The live packet's grammar: the operation and attempt IDs are
    /// `[A-Za-z0-9._-]{1,128}` (so `transfer-stage` names its attempt
    /// without an execution label), and the fence is a positive safe
    /// integer. Anything else is refused rather than printed.
    #[test]
    fn amendment3_the_transfer_stage_is_in_the_packets_grammar() {
        let stage = |operation: &str, attempt: &str, fence: u64| {
            transfer_stage(TENANT, operation, attempt, fence, "name", "etag", b"{}")
        };
        let operation = "2".repeat(32);
        let long = "a".repeat(129);
        assert!(stage(&operation, "worker-0123456789abcdef0123456789abcdef", 1).is_ok());
        assert!(stage(&operation, &"a._-Z9".repeat(21), MAX_SAFE_INTEGER).is_ok());
        for (operation, attempt, fence) in [
            (operation.as_str(), "worker-0123", 0),
            (operation.as_str(), "worker-0123", MAX_SAFE_INTEGER + 1),
            (operation.as_str(), "worker-0123@aca-execution:job-1", 1),
            (operation.as_str(), long.as_str(), 1),
            (operation.as_str(), "", 1),
            ("op/1", "worker-0123", 1),
            ("", "worker-0123", 1),
        ] {
            assert_eq!(
                stage(operation, attempt, fence).unwrap_err().code,
                "campaign_binding_unencodable",
                "{operation} {attempt} {fence}"
            );
        }
    }

    use crate::server::tenant_provisioning::landed_fixture::Landed;

    const ATTEMPT: &str = "worker-0123456789abcdef0123456789abcdef";

    /// T over a served disposable-v1 authority, in a store of its own
    /// under `authority/` (`Landed::over`), with a head or without one, and
    /// the `transfer::Authority` the transfer verbs connect to it.
    fn transferred(head: bool) -> (Landed, Arc<Memory>, super::super::transfer::Authority) {
        use crate::server::authority::{AuthorityStore, HeadRef, WriterProfile};
        let store = Arc::new(Memory::default());
        let authority = AuthorityStore::new(store.clone(), "authority/".into());
        let created = authority
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (claim, claimed) = authority.claim(&created, 42).unwrap();
        if head {
            authority
                .advance_head(
                    &claim,
                    &claimed,
                    HeadRef {
                        epoch: 1,
                        set_id: "20261204T000000Z-0123456789abcdef".into(),
                        manifest_sha256: "c".repeat(64),
                        index_sha256: Some("d".repeat(64)),
                        sequence: 10,
                        chain_sha256: "e".repeat(64),
                    },
                )
                .unwrap();
        }
        let lab = Landed::over(store.clone(), "authority/");
        let connected = super::super::transfer::Authority::new(
            store.clone(),
            "authority/",
            "https://target.example/container",
        );
        (lab, store, connected)
    }

    /// `transfer-stage` of `operation` over `lab`'s stores, as `authority`:
    /// its result and output.
    fn staged(
        lab: &Landed,
        authority: &super::super::transfer::Authority,
        operation: &str,
    ) -> (Result<Value, ApiError>, Vec<u8>) {
        let mut out = Vec::new();
        let result = transfer_stage_verb(
            lab.operations(),
            lab.objects(),
            authority,
            operation,
            ATTEMPT,
            &mut out,
        );
        (result, out)
    }

    /// The one reservation claim T's phase two wrote, in the operation
    /// records' store: its name, and its exact bytes and ETag.
    fn reservation_claim(lab: &Landed) -> (String, Vec<u8>, String) {
        let names = lab
            .memory()
            .list("ops/failover/failover-reservations/")
            .unwrap();
        let [name] = names.as_slice() else {
            panic!("one claim: {names:?}")
        };
        let blob = lab.memory().get(name, 1 << 20).unwrap();
        (name.clone(), blob.bytes, blob.etag)
    }

    /// Every object in `store`, with its ETag.
    fn objects_of(store: &Memory) -> Vec<(String, String)> {
        store
            .names()
            .into_iter()
            .map(|name| {
                let etag = store.get(&name, 1 << 20).unwrap().etag;
                (name, etag)
            })
            .collect()
    }

    /// Amendment 3 P3: the one stage line names the transfer, the attempt,
    /// the fence the next suffix claim takes (the journal's plus one), and
    /// the reservation claim T ran under, by its name, ETag and exact
    /// bytes, read through the operation records' store. Nothing is
    /// written, and the next claim from that predecessor takes exactly
    /// that fence.
    #[test]
    fn e7_transfer_stage_prints_the_stage_the_next_claim_takes() {
        let (lab, store, authority) = transferred(true);
        let operation = lab.intent().operation_id.clone();
        let (name, bytes, etag) = reservation_claim(&lab);
        let fence = lab.operations().journal(&operation).unwrap().fence + 1;
        let before = (objects_of(lab.memory()), objects_of(&store));
        let (result, out) = staged(&lab, &authority, &operation);
        result.unwrap();
        let expected = line(
            C4_STAGE_MARKER,
            &transfer_stage(
                &lab.intent().tenant_id,
                &operation,
                ATTEMPT,
                fence,
                &name,
                &etag,
                &bytes,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), expected + "\n");
        assert_eq!(
            (objects_of(lab.memory()), objects_of(&store)),
            before,
            "it writes nothing"
        );
        assert_eq!(lab.claim(ATTEMPT).unwrap().fence_generation(), fence);
    }

    /// The stage needs the transfer's own authority, and a suffix: another
    /// authority prefix is `lifecycle_target_mismatch`, and a headless
    /// transfer of an unrouted tenant, which ends at T, is
    /// `suffix_headless`. An unknown operation is `operation_not_found`,
    /// and so is a malformed operation ID, before any store request.
    /// Nothing is printed.
    #[test]
    fn e7_transfer_stage_refuses_another_authority_a_transfer_without_a_suffix_or_no_operation() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let (lab, store, _) = transferred(true);
        let operation = lab.intent().operation_id.clone();
        let other = super::super::transfer::Authority::new(
            store,
            "other/",
            "https://target.example/container",
        );
        let (headless, _, authority) = transferred(false);
        let unknown = "f".repeat(32);
        for (lab, authority, operation, code) in [
            (
                &lab,
                &other,
                operation.as_str(),
                "lifecycle_target_mismatch",
            ),
            (
                &headless,
                &authority,
                headless.intent().operation_id.as_str(),
                "suffix_headless",
            ),
            (
                &headless,
                &authority,
                unknown.as_str(),
                "operation_not_found",
            ),
        ] {
            let (result, out) = staged(lab, authority, operation);
            assert_eq!(result.unwrap_err().code, code, "{operation}");
            assert!(out.is_empty(), "{operation}");
        }
        headless
            .memory()
            .fault(Op::Get, "", Fault::Refuse, 0, usize::MAX);
        let (result, out) = staged(&headless, &authority, "not-an-operation");
        assert_eq!(result.unwrap_err().code, "operation_not_found");
        assert!(out.is_empty());
    }

    /// The reservation is resolved again after its claim's bytes are read,
    /// so the line is printed only while that claim is still the one T ran
    /// under. Here that second resolution cannot read the claim: 503
    /// `transfer_indeterminate`, and nothing is printed. A first world pins
    /// the read count (one read per resolution, and the verb's own), so
    /// the fault in the second lands on the second resolution.
    #[test]
    fn e7_transfer_stage_resolves_the_reservation_again_after_reading_its_claim() {
        use crate::server::cloud_backup::{
            StoreError,
            fake::{Fault, Op},
        };
        let (pinned, _, authority) = transferred(true);
        let (name, _, _) = reservation_claim(&pinned);
        pinned.memory().fault(Op::Get, &name, Fault::Before, 3, 1);
        let (result, out) = staged(&pinned, &authority, &pinned.intent().operation_id);
        result.unwrap();
        assert_eq!(String::from_utf8(out).unwrap().lines().count(), 1);
        assert!(matches!(
            pinned.memory().get(&name, 1 << 20),
            Err(StoreError::Unknown(_))
        ));
        let (lab, _, authority) = transferred(true);
        let (name, _, _) = reservation_claim(&lab);
        lab.memory().fault(Op::Get, &name, Fault::Before, 2, 1);
        let (result, out) = staged(&lab, &authority, &lab.intent().operation_id);
        assert_eq!(result.unwrap_err().code, "transfer_indeterminate");
        assert!(out.is_empty());
    }

    /// Arms `then` to run just before the verb's own read of the claim
    /// `name`: the second read of that object, after the first
    /// resolution's and before the second resolution's.
    fn before_the_verbs_read(
        lab: &Landed,
        name: &str,
        then: impl FnOnce(&Memory) + Send + 'static,
    ) {
        use crate::server::cloud_backup::fake::Op;
        let memory = lab.memory().clone();
        let needle = name.to_owned();
        lab.memory().hook(Op::Get, name, move || {
            let inner = memory.clone();
            memory.hook(Op::Get, &needle, move || then(&inner));
        });
    }

    /// The transfer-stage review's Medium: the line carries a claim that
    /// nothing supersedes. A newer-generation claim, written after the
    /// first resolution and just before the verb's own read of the claim,
    /// is 409 `transfer_refused`. Only the resolution after that read can
    /// see it. Nothing is printed.
    #[test]
    fn e7_transfer_stage_refuses_a_reservation_superseded_before_its_read() {
        let (lab, _, authority) = transferred(true);
        let (name, _, _) = reservation_claim(&lab);
        let stem = name.strip_suffix(".json").unwrap();
        let (directory, generation) = stem.split_at(stem.len() - 20);
        let newer = format!(
            "{directory}{:020}.json",
            generation.parse::<u64>().unwrap() + 1
        );
        let written = newer.clone();
        before_the_verbs_read(&lab, &name, move |memory| memory.set_raw(&written, b"{}"));
        let (result, out) = staged(&lab, &authority, &lab.intent().operation_id);
        let error = result.unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "transfer_refused")
        );
        assert!(out.is_empty());
        assert!(lab.memory().raw(&newer).is_some(), "the newer claim exists");
    }

    /// The transfer-stage review's first Low: the verb's own read of the
    /// claim, between the two resolutions, tells a claim that vanished (409
    /// `transfer_refused`) from one it could not read now (503
    /// `transfer_indeterminate`). The messages are the verb's own, not a
    /// resolution's. Nothing is printed.
    #[test]
    fn e7_transfer_stage_tells_a_vanished_claim_from_an_unreadable_one() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let (lab, _, authority) = transferred(true);
        let (name, _, _) = reservation_claim(&lab);
        lab.memory().fault(Op::Get, &name, Fault::Before, 1, 1);
        let unreadable = staged(&lab, &authority, &lab.intent().operation_id);
        let (gone, _, authority) = transferred(true);
        let (name, _, _) = reservation_claim(&gone);
        let removed = name.clone();
        before_the_verbs_read(&gone, &name, move |memory| memory.remove(&removed));
        let vanished = staged(&gone, &authority, &gone.intent().operation_id);
        for ((result, out), status, code, detail) in [
            (
                unreadable,
                StatusCode::SERVICE_UNAVAILABLE,
                "transfer_indeterminate",
                "could not be read now; nothing was printed; retry",
            ),
            (
                vanished,
                StatusCode::CONFLICT,
                "transfer_refused",
                "vanished or changed while it was read",
            ),
        ] {
            let error = result.unwrap_err();
            assert_eq!((error.status, error.code), (status, code));
            assert!(error.message.contains(detail), "{}", error.message);
            assert!(out.is_empty(), "{code}");
        }
    }

    /// The transfer-stage review's other Lows: a stage is a transfer's,
    /// after T and before its end.
    /// - An operation that is not a transfer is 422 `not_a_transfer`.
    /// - A transfer whose T has not landed is 409 `transfer_not_landed`.
    /// - An ended transfer is 409 `operation_terminal`, though its T landed
    ///   and its reservation still resolves.
    ///
    /// Nothing is printed.
    #[test]
    fn e7_transfer_stage_refuses_a_non_transfer_an_unlanded_transfer_and_an_ended_one() {
        use super::super::{Fleet, Payload, SCHEMA, Terminal, TerminalOutcome};
        const NOW: u64 = 1_700_000_000_000;
        let (lab, _, authority) = transferred(true);
        let intent = lab.intent().clone();
        let accept = |key: &str, payload: &Payload| {
            lab.operations()
                .accept("admin", key, payload, &[], NOW)
                .unwrap()
                .intent
                .operation_id
        };
        let readers = accept(
            "readers",
            &Payload::SetReaders {
                tenant_id: intent.tenant_id.clone(),
                fleet: Fleet::Absent {},
            },
        );
        let unlanded = accept("transfer-unlanded", &intent.payload);
        let ended = || {
            let terminal = Terminal {
                schema: SCHEMA.into(),
                operation_id: intent.operation_id.clone(),
                tenant_id: intent.tenant_id.clone(),
                request_digest: intent.request_digest.clone(),
                outcome: TerminalOutcome::Cancelled,
                sealed_unix_ms: NOW,
            };
            let name = lab.operations().name(&intent.operation_id, "terminal.json");
            lab.memory()
                .set_raw(&name, &serde_json::to_vec(&terminal).unwrap());
            intent.operation_id.clone()
        };
        let rows: [&dyn Fn() -> String; 3] = [&|| readers.clone(), &|| unlanded.clone(), &ended];
        let outcomes: Vec<_> = rows
            .into_iter()
            .map(|operation| {
                let (result, out) = staged(&lab, &authority, &operation());
                (result.err().map(|e| (e.status, e.code)), out.is_empty())
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                (
                    Some((StatusCode::UNPROCESSABLE_ENTITY, "not_a_transfer")),
                    true
                ),
                (Some((StatusCode::CONFLICT, "transfer_not_landed")), true),
                (Some((StatusCode::CONFLICT, "operation_terminal")), true),
            ]
        );
    }

    /// The CLI stage verb takes the operation and the authority target,
    /// beside the flags every verb takes, and refuses anything else before
    /// the admin directory is touched.
    #[test]
    fn e7_the_cli_stage_verb_takes_the_operation_and_the_authority_target() {
        let args = |values: &[&str]| {
            values
                .iter()
                .chain(&[
                    "--target-file",
                    "missing-target.json",
                    "--object",
                    "control/state.json",
                    "--admin-dir",
                    "missing-admin",
                ])
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };
        let operation = "2".repeat(32);
        let rows: [(&[&str], &str); 4] = [
            (
                &["transfer-stage", "--operation", &operation],
                "--authority-target-file is required",
            ),
            (
                &["transfer-stage", "--authority-target-file", "t.json"],
                "--operation is required",
            ),
            (
                &[
                    "transfer-stage",
                    "--operation",
                    &operation,
                    "--authority-target-file",
                    "t.json",
                    "--tenant",
                    TENANT,
                ],
                "invalid_arguments: --tenant applies to transfer-stage only with --request;",
            ),
            (
                &[
                    "transfer-stage",
                    "--operation",
                    &operation,
                    "--authority-target-file",
                    "missing-authority.json",
                ],
                "invalid_target: the authority target file could not be read consistently",
            ),
        ];
        for (refused, detail) in rows {
            let error = super::super::tenant_deployment_command(&args(refused)).unwrap_err();
            assert!(error.contains(detail), "{refused:?}: {error}");
        }
    }
}
