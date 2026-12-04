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
//! Item 0 scaffold: the resolvers, the builders and the line form are
//! implemented and pinned here. The verb itself refuses
//! `campaign_binding_unavailable` until WP-B1's loader is in lane I's base.
#![allow(dead_code)]

use std::path::Path;

use axum::http::StatusCode;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ApiError, Operations, sha256_hex};
use crate::server::{
    cloud_backup::Target,
    failover::operations::phase_two::lifecycle::{
        canonical_store,
        suffix::qualification::{
            ArchiveTargetDigest, ArchiveTargetSha256, Scope, TrustedStoreResolver,
            TrustedStoreScope,
        },
    },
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
fn stage_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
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

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "campaign_binding_unavailable",
        "DD-009 E7: campaign-binding needs WP-B1's verified seed chain; it prints nothing until lane I wires it after WP-B1 lands",
    )
}

/// The verb (frozen by item 0 amendment 2; amendment 3 adds the third and
/// fourth lines). The control target and the authority target are the
/// files the CLI was given. `operations` holds the operation records beside
/// the control state. `out` receives the four lines.
///
/// Refuses `campaign_binding_unavailable` and writes nothing until lane I
/// implements it over WP-B1's loader, in this order:
/// 1. read both target files;
/// 2. connect to the authority;
/// 3. read the authority target again, requiring the same bytes;
/// 4. read the authority record, which must have the disposable-v1 profile;
/// 5. verify `--tenant`'s chain against that record and the bytes;
/// 6. read the authorization object, and the chain's `seed-intent.json`
///    and `seed-receipt.json`, each by its name, ETag and SHA-256;
/// 7. render the four lines, then write them in order.
pub(super) fn campaign_binding(
    operations: &Operations,
    control_target: &Path,
    authority_target: &Path,
    authority_key: Option<&Path>,
    tenant: &str,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    let _ = (
        operations,
        control_target,
        authority_target,
        authority_key,
        tenant,
        out,
    );
    Err(unavailable())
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

    /// The item 0 scaffold refuses and writes nothing.
    #[test]
    fn amendment2_the_verb_refuses_until_wp_b1() {
        let operations = Operations::new(Arc::new(Memory::default()), "control/tenant-operations");
        let mut out = Vec::new();
        let error = campaign_binding(
            &operations,
            Path::new("control.json"),
            Path::new("authority.json"),
            None,
            TENANT,
            &mut out,
        )
        .unwrap_err();
        assert_eq!(error.code, "campaign_binding_unavailable");
        assert!(out.is_empty());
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
}
