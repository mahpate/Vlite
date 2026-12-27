//! design-tenant-provisioning EPIC-005 ITEM-012/013 (input slice): the pure,
//! strict resolution of a `set_readers` operation's retained
//! `Fleet::Present` inputs, the reader profile (explicit or ACA internal)
//! and its manual scaling rule (`vlite.reader-scaling/1`).
//!
//! Resolution reads only the operation's verified retained content and
//! caller-supplied context. It contacts no store, cloud, DNS or file system,
//! verifies declarations only and has no effect: [`Resolved`] is data for a later
//! composition, never a preflight, qualification, pin-scope or routing
//! permission. The PinScope (ITEM-008), qualification, quota, budget
//! (OD-006), observed-fleet and activation gates are unchanged, and the
//! route stays `writer_only` (HA:ITEM-021).
//!
//! A content digest is integrity, not provenance: an [`Approval`] supplied
//! by the controller must pin both digests and every binding (tenant,
//! reader app, environment, endpoint, audience, credential reference). No
//! approval is a refusal; there is no waiver.
//!
//! The profile carries its explicit private endpoint (the operation payload
//! and its serialization are unchanged) and the exact non-secret files the
//! reader process reads, so every file reference the container makes is
//! resolved and checked here, by POSIX path, without a file-system loader.
//! Anything this slice cannot verify is refused with a specific code.
#![allow(dead_code)]

use super::*;
use crate::server::cloud_backup::{self, AuthMode};
use crate::server::control_state::{ReadRouting, Source};
use crate::server::gateway_trust;
use crate::server::principal_envelope::{Policy, Verifier};
use crate::server::reader_apply::EnrollmentTarget;
use crate::server::reader_apply::enrollment::{self, Expect, VerifiedEnrollment};
use crate::server::unique_json::UniqueJson;

mod first;
pub(super) use first::FirstReader;

pub(super) struct Legacy(());

pub(super) enum ReaderClass {
    Legacy(Legacy),
    Managed,
}

pub(super) fn classify(snapshot: &Snapshot, tenant: &str) -> ReaderClass {
    let profile = snapshot.writer_profile(tenant);
    #[cfg(test)]
    let profile = if ALWAYS_LEGACY.get() { None } else { profile };
    match profile {
        None => ReaderClass::Legacy(Legacy(())),
        Some(crate::server::authority::WriterProfile::DisposableV1) => ReaderClass::Managed,
    }
}

/// Only the worker and its evidence collector can resolve an existing
/// encrypted app. Credential delivery always uses the create-only path.
pub(super) fn dispatch_change(
    ops: &Operations,
    class: ReaderClass,
    loaded: &Loaded,
    stored: &archive_target::Reader,
    coordination: Option<&cloud_backup::Sets>,
    route_binding_generation: Option<u64>,
) -> Result<(Resolved, Option<VerifiedEnrollment>), ApiError> {
    if stored.encrypted
        && let Some(approval) = &stored.approval
        && approval.key_secret_ref.is_some()
        && key_reference(
            &loaded.intent.operation_id,
            &loaded.intent.tenant_id,
            &approval.reader_app_id,
        )
        .is_err()
    {
        let verified = match class {
            ReaderClass::Legacy(_) => None,
            ReaderClass::Managed => Some(verify_enrollment(
                loaded,
                stored,
                coordination,
                route_binding_generation,
            )?),
        };
        let (change, _) = resolve_scale(ops, loaded, stored, verified.as_ref())?;
        return Ok((change, verified));
    }
    dispatch(
        class,
        loaded,
        stored,
        coordination,
        route_binding_generation,
    )
}

/// Borrowed for one credential request. Neither the profile nor the ARM
/// adapter selects the coordination store or supplies a route generation.
#[derive(Clone, Copy)]
pub(super) struct CredentialEnrollment<'a> {
    pub(super) port: &'a cloud_backup::Sets,
    pub(super) verified: &'a VerifiedEnrollment,
}

impl CredentialEnrollment<'_> {
    /// Same-claim advancement is valid between attempts, not within one admission.
    pub(super) fn current(&self) -> Result<crate::server::authority::Observed, ApiError> {
        let binding = self.verified.binding();
        self.port
            .read_authority()?
            .filter(|observed| {
                observed.etag == binding.authority_etag
                    && observed.record.revision == binding.authority_revision
            })
            .ok_or_else(|| {
                conflict(
                    "reader_enrollment_stale",
                    "strict enrollment evidence moved",
                )
            })
    }
}

pub(super) fn resolve_credentials(
    class: ReaderClass,
    loaded: &Loaded,
    stored: &archive_target::Reader,
    generation: Option<u64>,
    evidence: Option<CredentialEnrollment<'_>>,
) -> Result<Resolved, ApiError> {
    if matches!(class, ReaderClass::Managed) != evidence.is_some() {
        return Err(enrollment_unproven());
    }
    let (resolved, current) = dispatch(
        class,
        loaded,
        stored,
        evidence.map(|proof| proof.port),
        generation,
    )?;
    if current.as_ref().map(VerifiedEnrollment::binding)
        != evidence.map(|proof| proof.verified.binding())
    {
        return Err(conflict(
            "reader_enrollment_stale",
            "the reader enrollment changed before credential acquisition",
        ));
    }
    Ok(resolved)
}

pub(super) fn dispatch(
    class: ReaderClass,
    loaded: &Loaded,
    stored: &archive_target::Reader,
    coordination: Option<&cloud_backup::Sets>,
    route_binding_generation: Option<u64>,
) -> Result<(Resolved, Option<VerifiedEnrollment>), ApiError> {
    let (resolved, enrollment) = match class {
        ReaderClass::Legacy(legacy) => {
            let resolved = resolve(
                legacy,
                loaded,
                &stored.writer_apps,
                Some(&stored.archive),
                stored.approval.as_ref(),
            )?;
            (resolved, None)
        }
        ReaderClass::Managed => {
            let verified =
                verify_enrollment(loaded, stored, coordination, route_binding_generation)?;
            let resolved = resolve_dd009(
                loaded,
                &stored.writer_apps,
                Some(&stored.archive),
                stored.approval.as_ref(),
                &verified,
            )?;
            (resolved, Some(verified))
        }
    };
    if resolved.key_secret_ref.is_some() != stored.encrypted
        || (stored.encrypted
            && resolved.projection_deployment_id.as_ref() != Some(&stored.deployment_id))
    {
        return Err(mismatch(
            "the reader's encryption and deployment must match its writer",
        ));
    }
    Ok((resolved, enrollment))
}

fn verify_enrollment(
    loaded: &Loaded,
    stored: &archive_target::Reader,
    coordination: Option<&cloud_backup::Sets>,
    route_binding_generation: Option<u64>,
) -> Result<VerifiedEnrollment, ApiError> {
    let port = coordination.ok_or_else(|| {
        conflict(
            "reader_enrollment_unproven",
            "the strict enrollment verifier is not available",
        )
    })?;
    let Payload::SetReaders {
        fleet: Fleet::Present { reader_profile, .. },
        ..
    } = &loaded.intent.payload
    else {
        return Err(enrollment_unproven());
    };
    let profile = loaded
        .contents
        .get(reader_profile)
        .filter(|bytes| sha256_hex(bytes) == *reader_profile)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "operation_input_unavailable",
                "retained operation content is missing or corrupt",
            )
        })?;
    enrollment::verify(
        port,
        &stored.archive.prefix,
        &retained_archive_target(profile)?,
        Expect {
            lifecycle: None,
            route_binding_generation: route_binding_generation.ok_or_else(enrollment_unproven)?,
        },
    )
}

fn retained_archive_target(profile: &[u8]) -> Result<Vec<u8>, ApiError> {
    let doc: ProfileDoc = document(
        profile,
        MAX_PROFILE_BYTES,
        &[PROFILE_SCHEMA, INTERNAL_SCHEMA],
        profile_invalid,
    )?;
    let mut applies = doc
        .files
        .iter()
        .filter(|file| file.kind == FileKind::ReaderApply);
    let apply = applies
        .next()
        .filter(|_| applies.next().is_none())
        .ok_or_else(|| profile_invalid("the reader profile needs exactly one apply file"))?;
    let apply: ApplyFile = typed(&apply.content)?;
    let mut targets = doc
        .files
        .iter()
        .filter(|file| file.path == apply.target_file && file.kind == FileKind::StorageTarget);
    let target = targets
        .next()
        .filter(|_| targets.next().is_none())
        .ok_or_else(|| unresolved("the reader archive target must resolve exactly once"))?;
    serde_json::to_vec(&target.content)
        .map_err(|_| profile_invalid("the reader archive target is invalid"))
}

#[cfg(test)]
thread_local! {
    static ALWAYS_LEGACY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static RESOLVE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn with_legacy_classifier<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            ALWAYS_LEGACY.set(self.0);
        }
    }
    let _reset = Reset(ALWAYS_LEGACY.replace(true));
    f()
}

#[cfg(test)]
pub(super) fn legacy_for_test() -> Legacy {
    with_legacy_classifier(|| {
        static SNAPSHOT: std::sync::OnceLock<Snapshot> = std::sync::OnceLock::new();
        let snapshot = SNAPSHOT.get_or_init(|| {
            let directory = tempfile::tempdir().unwrap();
            let credentials = credentials::Store::load(directory.path()).unwrap();
            Snapshot::import(&credentials, None).unwrap()
        });
        let ReaderClass::Legacy(legacy) = classify(snapshot, "") else {
            panic!("test classifier must return Legacy");
        };
        legacy
    })
}

pub(super) const PROFILE_SCHEMA: &str = "vlite.reader-profile/1";
const INTERNAL_SCHEMA: &str = "vlite.reader-profile/1-aca-internal";
pub(super) const SCALING_SCHEMA: &str = "vlite.reader-scaling/1";
/// Bounds on the retained documents and each projected file (the reader
/// runtime's own configuration bound).
const MAX_PROFILE_BYTES: usize = 256 * 1024;
const MAX_SCALING_BYTES: usize = 4 * 1024;
const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 8;

/// The kinds of file a reader process reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileKind {
    /// `--reader-apply-file`.
    ReaderApply,
    /// `--gateway-trust-file`.
    GatewayTrust,
    /// A storage target (`target_file`), managed identity only.
    StorageTarget,
    /// The gateway's public key bundle.
    PublicKeyBundle,
}

/// The controller's approval of one exact reader input pair. Each field
/// must equal the resolved value; a hash alone is never approval. Stored
/// create-only by an administrator, bound to the tenant's deployment, target
/// generation and create ([`archive_target::approve_readers`]); never read
/// from the request or the reader inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Approval {
    pub(super) reader_profile: String,
    pub(super) scaling_rule: String,
    pub(super) tenant_id: String,
    pub(super) reader_app_id: String,
    pub(super) environment_id: String,
    pub(super) endpoint: String,
    pub(super) audience: String,
    pub(super) token_secret_ref: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_key"
    )]
    pub(super) key_secret_ref: Option<String>,
    /// The reader delivery slice: each declared ACA secret projection's
    /// reference and the SHA-256 of the exact file bytes it must deliver.
    /// A binding of the approved content to its declared source, never a
    /// proof that the platform secret holds it.
    pub(super) delivery: BTreeMap<String, String>,
    /// ha-reader-identity-contract: the reader's own user-assigned managed
    /// identity, which the profile must declare and both storage targets
    /// name by client ID. A binding check, never an access grant.
    pub(super) identity: Identity,
}

fn present_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let reference = String::deserialize(d)?;
    if !reference
        .strip_prefix('k')
        .and_then(|s| s.strip_suffix("-g1"))
        .is_some_and(|s| is_hex(s, 16))
    {
        return Err(serde::de::Error::custom("invalid reader key reference"));
    }
    Ok(Some(reference))
}

pub(super) fn key_reference(operation: &str, tenant: &str, app: &str) -> Result<String, ApiError> {
    if !is_hex(tenant, 32)
        || !matches!(resource_id::parse(app), Some((resource_id::Type::ContainerApp, name))
            if aca::bound_app_name(operation, "reader").as_deref() == Some(name))
    {
        return Err(mismatch(
            "the encrypted reader must name its operation-bound app",
        ));
    }
    let digest = sha256_hex(
        format!(
            "vlite.reader-key/1\0{operation}\0{tenant}\0{}",
            app.to_ascii_lowercase()
        )
        .as_bytes(),
    );
    Ok(format!("k{}-g1", &digest[..16]))
}

/// ha-reader-identity-contract: one user-assigned managed identity, by its
/// ARM resource ID (compared case-insensitively) and client ID (a lowercase
/// GUID, compared exactly). Which client ID belongs to which resource is
/// what the trusted caller asserts; nothing here verifies it on Azure.
/// ITEM-010: the ARM adapter reads it once, GET-only, before a new
/// encrypted reader's or generated installer's secret-bearing create, and
/// refuses that create unless Azure maps it as declared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    pub(super) resource_id: String,
    pub(super) client_id: String,
}

impl Identity {
    pub(super) fn valid(&self) -> bool {
        user_assigned(&self.resource_id) && lower_guid(&self.client_id)
    }

    /// The all-zero client ID: GUID-shaped but never a real managed
    /// identity. Refused only on fresh submissions; [`Identity::valid`]
    /// still admits it so historical records load and replay unchanged.
    pub(super) fn nil_client(&self) -> bool {
        self.client_id == "00000000-0000-0000-0000-000000000000"
    }

    /// The same identity by either name.
    pub(super) fn shares(&self, other: &Identity) -> bool {
        self.resource_id.eq_ignore_ascii_case(&other.resource_id)
            || self.client_id.eq_ignore_ascii_case(&other.client_id)
    }
}

/// The tenant's writer archive location, as the trusted caller knows it
/// from its own authoritative record of the tenant (never from the
/// request or the reader inputs). The reader's archive target must name
/// exactly this location, its control target exactly the same record's
/// `control_projection`; without it resolution refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Archive {
    pub(super) tenant_id: String,
    pub(super) account: String,
    pub(super) container: String,
    pub(super) coordination_container: Option<String>,
    pub(super) prefix: String,
    /// ha-reader-identity-contract: every writer-side identity that can
    /// write this archive, from the same authoritative record. A reader
    /// identity must be none of them; without them resolution refuses.
    pub(super) writer_identities: Vec<Identity>,
    /// The tenant's control-projection location, from the same
    /// authoritative record (never derived from the archive, nor read from
    /// the reader inputs). The reader's control target must name exactly
    /// it; without it resolution refuses (`reader_projection_unbound`).
    pub(super) control_projection: Option<ProjectionTarget>,
}

impl Archive {
    pub(super) fn managed_target(&self, client_id: Option<String>) -> cloud_backup::Target {
        cloud_backup::Target {
            account: self.account.clone(),
            container: self.container.clone(),
            coordination_container: self.coordination_container.clone(),
            prefix: self.prefix.clone(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id,
        }
    }
}

/// Where a tenant's control projection is read: a managed-identity Blob
/// location at the account's default endpoint, named create-only in the
/// tenant's archive target record. A declaration of where it must be,
/// never proof that a projection was published there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProjectionTarget {
    pub(super) account: String,
    pub(super) container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) coordination_container: Option<String>,
    pub(super) prefix: String,
}

/// A file to project into the reader container, by absolute POSIX path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectedFile {
    pub(super) path: String,
    pub(super) kind: FileKind,
    pub(super) bytes: Vec<u8>,
}

/// ha-reader-materialization-contract: one ACA secret a reader projects,
/// prepared offline from a retained file: its generation-specific name, the
/// path it is projected at, its exact bytes (the secret value an authorized
/// writer would set, never rewritten) and their SHA-256, the approved
/// digest. Preparation only: nothing here writes it, owns it or proves any
/// live secret of that name holds these bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SecretFile {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) bytes: Vec<u8>,
    pub(super) sha256: String,
}

/// Resolved reader inputs: data only, no permission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Resolved {
    pub(super) tenant_id: String,
    pub(super) reader_profile: String,
    pub(super) scaling_rule: String,
    pub(super) reader: aca::Desired,
    pub(super) profile: aca::Profile,
    pub(super) environment_id: String,
    pub(super) endpoint: String,
    pub(super) audience: String,
    pub(super) min_replicas: u32,
    pub(super) max_replicas: u32,
    pub(super) staleness_bound_ms: u64,
    pub(super) capacity_bytes: u64,
    /// The platform secret for the reader's token file or legacy environment.
    pub(super) token_secret_ref: String,
    pub(super) key_secret_ref: Option<String>,
    pub(super) reader_create_operation: Option<String>,
    projection_deployment_id: Option<String>,
    pub(super) control_object: String,
    pub(super) files: Vec<ProjectedFile>,
    /// The reader delivery slice: the declared projection of `files` from
    /// existing ACA secrets of one generation (a declaration, not a source).
    pub(super) delivery: aca::Delivery,
    /// ha-reader-identity-contract: the declared, approved reader identity.
    pub(super) identity: Identity,
    /// ha-reader-materialization-contract: the prepared secret per
    /// projection, in layout order, each matching its approved digest.
    pub(super) secrets: Vec<SecretFile>,
}

/// Resolves `loaded`'s retained reader inputs against the anchored writer
/// apps and the controller's approval. Pure: no store, cloud, DNS or file
/// access, and nothing in the error repeats input content.
pub(super) fn resolve(
    _legacy: Legacy,
    loaded: &Loaded,
    writer_apps: &[String],
    archive: Option<&Archive>,
    approval: Option<&Approval>,
) -> Result<Resolved, ApiError> {
    #[cfg(test)]
    RESOLVE_CALLS.set(RESOLVE_CALLS.get() + 1);
    resolve_profile(
        loaded,
        writer_apps,
        archive,
        approval,
        None,
        &loaded.intent.operation_id,
    )
}

fn resolve_profile(
    loaded: &Loaded,
    writer_apps: &[String],
    archive: Option<&Archive>,
    approval: Option<&Approval>,
    verified: Option<&VerifiedEnrollment>,
    key_operation: &str,
) -> Result<Resolved, ApiError> {
    let Payload::SetReaders {
        tenant_id,
        fleet:
            Fleet::Present {
                min_replicas,
                max_replicas,
                reader_profile,
                scaling_rule,
                read_routing,
            },
    } = &loaded.intent.payload
    else {
        return Err(conflict(
            "profile_unsupported",
            "only a present reader fleet has reader inputs",
        ));
    };
    if *read_routing != ReadRouting::WriterOnly {
        return Err(conflict(
            "reader_routing_unqualified",
            "routing reads to readers is not qualified; the route stays writer-only",
        ));
    }
    if *tenant_id != loaded.intent.tenant_id {
        return Err(mismatch("the reader fleet names another tenant"));
    }
    let retained = |digest: &str| {
        loaded
            .contents
            .get(digest)
            .filter(|bytes| sha256_hex(bytes) == digest)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "operation_input_unavailable",
                    "retained operation content is missing or corrupt",
                )
            })
    };
    let (profile_bytes, scaling_bytes) = (retained(reader_profile)?, retained(scaling_rule)?);
    // The store-bound archive record first: it reads no retained content,
    // so a tenant whose storage authority is absent, foreign or unbound is
    // named as such even while every other evidence source is missing.
    let archive = archive.ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "reader_archive_unavailable",
            "the tenant's writer archive is not known, so the reader's storage targets cannot be bound",
        )
    })?;
    if archive.tenant_id != *tenant_id {
        return Err(archive_mismatch());
    }
    if archive.writer_identities.is_empty()
        || !archive.writer_identities.iter().all(Identity::valid)
    {
        return Err(conflict(
            "reader_identity_unanchored",
            "the tenant's writer identities are not known as user-assigned identities, so the reader identity cannot be shown distinct",
        ));
    }
    if archive.control_projection.is_none() {
        return Err(projection_unbound());
    }
    // Approval before interpretation: unapproved content is not read.
    let approval = approval.ok_or_else(approval_unavailable)?;
    if approval.reader_profile != *reader_profile
        || approval.scaling_rule != *scaling_rule
        || approval.tenant_id != *tenant_id
    {
        return Err(unapproved());
    }
    let resolved = interpret(
        profile_bytes,
        scaling_bytes,
        archive,
        verified,
        key_operation,
        writer_apps,
        (*min_replicas, *max_replicas),
    )?;
    if approval.reader_app_id != resolved.reader.resource
        || approval.environment_id != resolved.environment_id
        || approval.endpoint != resolved.endpoint
        || approval.audience != resolved.audience
        || approval.token_secret_ref != resolved.token_secret_ref
        || approval.key_secret_ref != resolved.key_secret_ref
        || !approval
            .identity
            .resource_id
            .eq_ignore_ascii_case(&resolved.identity.resource_id)
        || approval.identity.client_id != resolved.identity.client_id
    {
        return Err(unapproved());
    }
    if approval.delivery != resolved.delivery_digests() {
        return Err(conflict(
            "reader_delivery_unapproved",
            "the reader's declared secret projections differ from the controller's approval",
        ));
    }
    Ok(resolved)
}

impl Resolved {
    fn delivery_digests(&self) -> BTreeMap<String, String> {
        self.secrets
            .iter()
            .map(|secret| (secret.name.clone(), secret.sha256.clone()))
            .collect()
    }

    /// Only the approved configuration files, never the startup token or database key.
    pub(super) fn expected_projection(&self) -> Result<Value, ApiError> {
        let deployment = self
            .projection_deployment_id
            .as_deref()
            .ok_or_else(projection_unbound)?;
        let (_, app) = self
            .reader
            .resource
            .rsplit_once('/')
            .ok_or_else(projection_unbound)?;
        let mut digests = serde_json::Map::new();
        for file in &self.secrets {
            let Some((aca::READER_SECRET_MOUNT, name)) = file.path.rsplit_once('/') else {
                return Err(projection_unbound());
            };
            if digests
                .insert(name.to_owned(), json!(file.sha256))
                .is_some()
            {
                return Err(projection_unbound());
            }
        }
        crate::server::secret_projection::SecretProjection::expected_reader(
            deployment,
            app,
            self.delivery.generation,
            &digests,
        )
        .map_err(|_| projection_unbound())
    }
}

// Only for a locally generated draft or an already approved retained pair.
fn interpret(
    profile_bytes: &[u8],
    scaling_bytes: &[u8],
    archive: &Archive,
    verified: Option<&VerifiedEnrollment>,
    key_operation: &str,
    writer_apps: &[String],
    replicas: (u32, u32),
) -> Result<Resolved, ApiError> {
    let tenant_id = &archive.tenant_id;
    let bound = archive
        .control_projection
        .as_ref()
        .ok_or_else(projection_unbound)?;
    if writer_apps.is_empty()
        || !writer_apps.iter().all(|writer| {
            // ARM names compare case-insensitively; the grammar is strict.
            matches!(
                resource_id::parse(&writer.to_ascii_lowercase()),
                Some((resource_id::Type::ContainerApp, _))
            )
        })
    {
        return Err(conflict(
            "reader_anchor_unavailable",
            "the tenant's writer apps are not known as container app resource IDs, so the reader app cannot be shown distinct",
        ));
    }

    let scaling: ScalingDoc = document(
        scaling_bytes,
        MAX_SCALING_BYTES,
        &[SCALING_SCHEMA],
        scaling_invalid,
    )?;
    let doc: ProfileDoc = document(
        profile_bytes,
        MAX_PROFILE_BYTES,
        &[PROFILE_SCHEMA, INTERNAL_SCHEMA],
        profile_invalid,
    )?;
    if scaling.min_replicas == 0 || scaling.min_replicas > scaling.max_replicas {
        return Err(scaling_invalid(
            "the scaling rule needs 1 <= min_replicas <= max_replicas",
        ));
    }
    if doc.tenant_id != *tenant_id {
        return Err(mismatch("the reader profile names another tenant"));
    }
    if !text(&doc.audience) {
        return Err(profile_invalid(
            "the reader audience must be 1..=2048 printable characters",
        ));
    }
    if doc.schema == PROFILE_SCHEMA {
        endpoint(&doc.endpoint)?;
    }
    if !matches!(
        resource_id::parse(&doc.reader_app_id),
        Some((resource_id::Type::ContainerApp, _))
    ) || !matches!(
        resource_id::parse(&doc.environment_id),
        Some((resource_id::Type::ManagedEnvironment, _))
    ) {
        return Err(profile_invalid(
            "the reader profile must name a container app and a managed environment",
        ));
    }
    if scaling.reader_app_id != doc.reader_app_id
        || (scaling.min_replicas, scaling.max_replicas) != replicas
    {
        return Err(mismatch(
            "the scaling rule, the reader profile and the intent must name the same app and replica bounds",
        ));
    }
    if writer_apps
        .iter()
        .any(|writer| writer.eq_ignore_ascii_case(&doc.reader_app_id))
    {
        return Err(conflict(
            "reader_app_mismatch",
            "a reader app ID names one of the tenant's writer apps (ARM IDs compare case-insensitively)",
        ));
    }

    // The frozen ITEM-012 reader contract over the resources alone, with
    // the delivery slice's one permitted layout.
    let resources = serde_json::to_vec(&json!({ "resources": doc.resources }))
        .map_err(|_| profile_invalid("the reader profile resources are invalid"))?;
    let profile = aca::Profile::parse_reader(&resources).map_err(|error| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "reader_profile_invalid",
            error.message,
        )
    })?;
    let reader = profile.reader()?.clone();
    if reader.resource != doc.reader_app_id {
        return Err(mismatch("the reader profile owns another app"));
    }
    let bodies = profile.bodies();
    if bodies.len() != 2 {
        return Err(profile_invalid(
            "a reader profile names exactly its reader app and that app's environment",
        ));
    }
    if !bodies.contains_key(&doc.environment_id) {
        return Err(mismatch("the reader profile names another environment"));
    }
    let body = &bodies[&doc.reader_app_id];
    let mut process = app(body, &doc, scaling.min_replicas, scaling.max_replicas)?;
    if doc.schema == INTERNAL_SCHEMA
        && (process.key_secret_ref.is_none()
            || !internal_endpoint(&doc, body, &bodies[&doc.environment_id])?)
    {
        return Err(endpoint_invalid(
            "the encrypted reader's internal origin must match its app and verified environment domain",
        ));
    }
    let resource_id = identity(body)?;
    if process.key_secret_ref.is_some() && !aca::image_registry_matches(body, &resource_id) {
        return Err(role_unsafe(
            "the encrypted reader's registry must match its image and use only the reader identity",
        ));
    }
    let ResolvedFiles {
        files,
        client_id,
        staleness_bound_ms,
        capacity_bytes,
        control_object,
    } = files(&doc, &process, archive, bound, verified)?;
    let identity = Identity {
        resource_id,
        client_id,
    };
    if archive
        .writer_identities
        .iter()
        .any(|writer| identity.shares(writer))
    {
        return Err(shared());
    }
    // Every retained file reaches the container only through the declared
    // projection, at the path its role reads (checked in `files`).
    let delivery = aca::reader_delivery(body)?.ok_or_else(|| {
        undelivered("the reader app must declare the reader layout that projects its files")
    })?;
    match (process.token_file, &delivery.token) {
        (true, Some(token)) => process.token_secret_ref = token.clone(),
        (false, None) => {}
        (true, None) => {
            return Err(undelivered(
                "the reader's --token-file needs the reader layout's startup token volume",
            ));
        }
        (false, Some(_)) => {
            return Err(role_unsafe(
                "the reader layout's startup token volume needs --token-file and no VLITE_AUTH_TOKEN",
            ));
        }
    }
    if let Some((_, app, generation)) = &process.binding {
        let owned = doc.reader_app_id.rsplit('/').next().unwrap_or_default();
        if !app.eq_ignore_ascii_case(owned) || u64::from(*generation) != delivery.generation {
            return Err(mismatch(
                "the reader's projection binding must name its own app and its delivered secret generation",
            ));
        }
    }
    if let Some(reference) = &process.key_secret_ref
        && (!process.token_file
            || process.binding.is_none()
            || *reference != key_reference(key_operation, tenant_id, &doc.reader_app_id)?
            || *reference == process.token_secret_ref
            || delivery
                .projections
                .iter()
                .any(|(name, _)| name == reference))
    {
        return Err(role_unsafe(
            "the reader database key requires an operation-bound reader with its own startup token file",
        ));
    }
    if delivery
        .projections
        .iter()
        .any(|(reference, _)| *reference == process.token_secret_ref)
    {
        return Err(role_unsafe(
            "the reader token must not reference a projected file's secret",
        ));
    }
    let secrets = delivered(&delivery, &files)?;
    Ok(Resolved {
        tenant_id: tenant_id.clone(),
        reader_profile: sha256_hex(profile_bytes),
        scaling_rule: sha256_hex(scaling_bytes),
        reader,
        profile: profile.clone(),
        environment_id: doc.environment_id,
        endpoint: doc.endpoint,
        audience: doc.audience,
        min_replicas: scaling.min_replicas,
        max_replicas: scaling.max_replicas,
        staleness_bound_ms,
        capacity_bytes,
        token_secret_ref: process.token_secret_ref,
        reader_create_operation: process
            .key_secret_ref
            .as_ref()
            .map(|_| key_operation.to_owned()),
        key_secret_ref: process.key_secret_ref,
        projection_deployment_id: process.binding.map(|(deployment, _, _)| deployment),
        control_object,
        files,
        delivery,
        identity,
        secrets,
    })
}

/// DD-009's explicitly selected managed-profile boundary. The caller must
/// select this from trusted tenant state, never from optional retained content.
///
/// The retained enrollment must equal the authenticated derivation; a profile
/// cannot authorize itself or bypass any of the later file checks.
pub(super) fn resolve_dd009(
    loaded: &Loaded,
    writer_apps: &[String],
    archive: Option<&Archive>,
    approval: Option<&Approval>,
    verified: &VerifiedEnrollment,
) -> Result<Resolved, ApiError> {
    resolve_profile(
        loaded,
        writer_apps,
        archive,
        approval,
        Some(verified),
        &loaded.intent.operation_id,
    )
}

/// A generation is an index, not proof of creation. Reconstruct the
/// originating operation from its own approved inputs, then require both
/// immutable records and an exact scale-only change. The driver separately
/// checks the settled create, receipt and route against its reservation.
pub(super) fn resolve_scale(
    ops: &Operations,
    loaded: &Loaded,
    stored: &archive_target::Reader,
    verified: Option<&VerifiedEnrollment>,
) -> Result<(Resolved, Resolved), ApiError> {
    let refuse =
        || mismatch("an encrypted reader scale requires its original approved app and generation");
    let approval = stored.approval.as_ref().ok_or_else(unapproved)?;
    let generation = approval
        .token_secret_ref
        .strip_prefix(aca::READER_TOKEN_PREFIX)
        .and_then(|s| s.strip_prefix("-g"))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| aca::reader_generation(*n))
        .ok_or_else(refuse)?;
    let tenant = &loaded.intent.tenant_id;
    let app = &approval.reader_app_id;
    let root = Materialization::root(ops, tenant, app, generation);
    let (bytes, _) = ops
        .get(&format!("{root}generation.json"))?
        .ok_or_else(refuse)?;
    let record: GenerationRecord = Operations::parse(&bytes)?;
    let origin = record
        .reader_create_operation
        .filter(|id| is_hex(id, 32))
        .ok_or_else(refuse)?;
    if origin == loaded.intent.operation_id
        || !stored.encrypted
        || approval.key_secret_ref.as_ref() != Some(&key_reference(&origin, tenant, app)?)
    {
        return Err(refuse());
    }
    let first = ops.load(&origin)?;
    if first.intent.tenant_id != *tenant
        || first.intent.request_digest
            != sha256_hex(&serde_json::to_vec(&first.intent.payload).map_err(|_| state_invalid())?)
    {
        return Err(refuse());
    }
    let prior = archive_target::for_reader(ops, &first.intent)?;
    if prior.create_operation != stored.create_operation
        || prior.create_request_digest != stored.create_request_digest
        || prior.target_generation != stored.target_generation
        || prior.deployment_id != stored.deployment_id
        || prior.archive != stored.archive
        || prior.writer_apps != stored.writer_apps
        || !prior.encrypted
    {
        return Err(refuse());
    }
    let original = resolve_profile(
        &first,
        &prior.writer_apps,
        Some(&prior.archive),
        prior.approval.as_ref(),
        verified,
        &origin,
    )?;
    let change = resolve_profile(
        loaded,
        &stored.writer_apps,
        Some(&stored.archive),
        Some(approval),
        verified,
        &origin,
    )?;
    if original.reader.resource != *app
        || original.delivery.generation != generation
        || original.key_secret_ref != change.key_secret_ref
        || original.identity != change.identity
        || original.delivery != change.delivery
        || original.projection_deployment_id.as_ref() != Some(&stored.deployment_id)
        || original.endpoint != change.endpoint
        || original.audience != change.audience
        || original.files != change.files
    {
        return Err(refuse());
    }
    let mut bodies = original.profile.bodies().clone();
    let scale = bodies
        .get_mut(app)
        .and_then(|body| body.pointer_mut("/properties/template/scale"))
        .ok_or_else(refuse)?;
    scale["minReplicas"] = json!(change.min_replicas);
    scale["maxReplicas"] = json!(change.max_replicas);
    if &bodies != change.profile.bodies() {
        return Err(refuse());
    }
    let binding = Materialization::of(ops, &origin, &original);
    same(&bytes, &binding.generation)?;
    if let Some(verified) = verified {
        binding.confirm_enrollment(ops, verified, None)?;
    } else {
        let [_, (name, expected)] = binding.objects();
        same(&ops.get(&name)?.ok_or_else(refuse)?.0, expected)?;
    }
    Ok((change, original))
}

/// Each projection's prepared [SecretFile]: the retained file it delivers,
/// in layout order. The layout projects every retained file exactly once.
fn delivered(
    delivery: &aca::Delivery,
    files: &[ProjectedFile],
) -> Result<Vec<SecretFile>, ApiError> {
    if files.len() != delivery.projections.len() {
        return Err(undelivered(
            "every retained reader file must be one projected secret file",
        ));
    }
    delivery
        .projections
        .iter()
        .map(|(reference, path)| {
            let file = files.iter().find(|f| f.path == *path).ok_or_else(|| {
                undelivered("every retained reader file must be one projected secret file")
            })?;
            Ok(SecretFile {
                name: reference.clone(),
                path: path.clone(),
                sha256: sha256_hex(&file.bytes),
                bytes: file.bytes.clone(),
            })
        })
        .collect()
}

/// ha-reader-materialization-journal: the durable, immutable intent to
/// materialize one resolved reader generation, in the operation store
/// beside the operation records (no new service). Two create-only objects:
///
/// - the generation binding,
///   `{prefix}/reader-materializations/{tenant}/{app}/g{N}/generation.json`
///   (`{app}`: the first 32 hex of the SHA-256 of the ASCII-lowercased
///   reader app ID): the tenant, the exact reader app ID, environment,
///   approved identity, generation, every prepared secret's name, path and
///   SHA-256, and the token and optional database key references (never values or file
///   bytes). Once written, every operation that delivers generation `N` of
///   that app must bind exactly the same bytes, so a generation is never
///   re-bound to other contents, identity or environment;
/// - the operation intent, `.../g{N}/{operation}.json`: the operation, the
///   retained profile and scaling digests and the SHA-256 of the exact
///   generation binding bytes.
///
/// [`Materialization::check`] reads both before the claim; a conflicting,
/// malformed or unreadable object refuses with no effect.
/// [`Materialization::record`] writes them, generation first, after the
/// claim and before any reservation or ARM effect, reconciling a lost
/// acknowledgement by exact read-back; an unconfirmed write is
/// indeterminate and is retried, never guessed. A record (or any metadata
/// match) is intent only: it is not proof that a secret was written, holds
/// these bytes, is owned by the tenant or is readable only by the reader,
/// and nothing here writes a secret (`reader_secret_source_unproven`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Materialization {
    root: String,
    generation: Vec<u8>,
    creator: String,
    operation: String,
    intent: Vec<u8>,
}

const GENERATION_SCHEMA: &str = "vlite.reader-materialization/1";
const INTENT_SCHEMA: &str = "vlite.reader-materialization-intent/1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationRecord {
    schema: String,
    tenant_id: String,
    reader_app_id: String,
    environment_id: String,
    identity_resource_id: String,
    identity_client_id: String,
    generation: u64,
    secrets: Vec<SecretRecord>,
    token_secret_ref: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_key"
    )]
    key_secret_ref: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_origin"
    )]
    reader_create_operation: Option<String>,
}

fn present_origin<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let operation = String::deserialize(d)?;
    if !is_hex(&operation, 32) {
        return Err(serde::de::Error::custom(
            "invalid reader creation operation",
        ));
    }
    Ok(Some(operation))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretRecord {
    name: String,
    path: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IntentRecord {
    schema: String,
    operation_id: String,
    tenant_id: String,
    reader_profile: String,
    scaling_rule: String,
    generation: u64,
    generation_sha256: String,
}

// Bind the exact enrollment used for the first encrypted reader PUT.
// An observation-only retry must not rewrite it as the writer advances.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnrollmentWitness {
    schema: String,
    operation_id: String,
    authority_revision: String,
    authority_etag: String,
    enrollment_etag: String,
    enrollment_sha256: String,
}

impl Materialization {
    fn root(ops: &Operations, tenant: &str, app: &str, generation: u64) -> String {
        let key = &sha256_hex(app.to_ascii_lowercase().as_bytes())[..32];
        format!(
            "{}/reader-materializations/{tenant}/{key}/g{generation}/",
            ops.prefix
        )
    }

    /// The intent of `operation_id` to materialize `resolved`'s generation.
    pub(super) fn of(ops: &Operations, operation_id: &str, resolved: &Resolved) -> Self {
        let app = &resolved.reader.resource;
        let generation = resolved.delivery.generation;
        let record = GenerationRecord {
            schema: GENERATION_SCHEMA.to_owned(),
            tenant_id: resolved.tenant_id.clone(),
            reader_app_id: app.clone(),
            environment_id: resolved.environment_id.clone(),
            identity_resource_id: resolved.identity.resource_id.clone(),
            identity_client_id: resolved.identity.client_id.clone(),
            generation,
            secrets: resolved
                .secrets
                .iter()
                .map(|s| SecretRecord {
                    name: s.name.clone(),
                    path: s.path.clone(),
                    sha256: s.sha256.clone(),
                })
                .collect(),
            token_secret_ref: resolved.token_secret_ref.clone(),
            key_secret_ref: resolved.key_secret_ref.clone(),
            reader_create_operation: resolved.reader_create_operation.clone(),
        };
        let generation_bytes = serde_json::to_vec(&record).expect("a plain record serializes");
        let intent = IntentRecord {
            schema: INTENT_SCHEMA.to_owned(),
            operation_id: operation_id.to_owned(),
            tenant_id: resolved.tenant_id.clone(),
            reader_profile: resolved.reader_profile.clone(),
            scaling_rule: resolved.scaling_rule.clone(),
            generation,
            generation_sha256: sha256_hex(&generation_bytes),
        };
        Self {
            root: Self::root(ops, &resolved.tenant_id, app, generation),
            generation: generation_bytes,
            creator: resolved
                .reader_create_operation
                .as_deref()
                .unwrap_or(operation_id)
                .to_owned(),
            operation: operation_id.to_owned(),
            intent: serde_json::to_vec(&intent).expect("a plain record serializes"),
        }
    }

    /// The two objects, generation binding first, with their exact bytes.
    pub(super) fn objects(&self) -> [(String, &[u8]); 2] {
        [
            (format!("{}generation.json", self.root), &self.generation),
            (
                format!("{}{}.json", self.root, self.operation),
                &self.intent,
            ),
        ]
    }

    /// A scale can only reuse an existing exact generation, never recreate it.
    pub(super) fn check(&self, ops: &Operations) -> Result<(), ApiError> {
        for (index, (name, bytes)) in self.objects().into_iter().enumerate() {
            if let Some((found, _)) = ops.get(&name)? {
                same(&found, bytes)?;
            } else if index == 0 && self.creator != self.operation {
                return Err(mismatch(
                    "the original encrypted reader generation is missing",
                ));
            }
        }
        Ok(())
    }

    /// Create-only, after the claim and before any other effect. Replays
    /// over its own exact bytes; a lost acknowledgement is reconciled by
    /// the read-back. Once a write was attempted and not refused outright,
    /// an object absent or unreadable on read-back is indeterminate (it may
    /// hold this attempt's record), never a known failure; only the same
    /// attempt retries it. Each write is admitted only while `fence` still
    /// holds the operation ([`Operations::holds`]): a superseded attempt
    /// records nothing more, refused `actuator_fence_stale`.
    pub(super) fn record(&self, ops: &Operations, fence: &Fence) -> Result<(), ApiError> {
        for (index, (name, bytes)) in self.objects().into_iter().enumerate() {
            ops.holds(&self.operation, fence)?;
            if index == 0 && self.creator != self.operation {
                let (found, _) = ops.get(&name)?.ok_or_else(|| {
                    mismatch("the original encrypted reader generation is missing")
                })?;
                same(&found, bytes)?;
                continue;
            }
            match ops.store.put(&name, bytes, Cond::Create) {
                Ok(_) => continue,
                Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
                Err(_) => return Err(unavailable()),
            }
            match ops.store.get(&name, MAX_BYTES) {
                Ok(blob) => same(&blob.bytes, bytes)?,
                Err(StoreError::TooLarge) => return Err(state_invalid()),
                Err(_) => return Err(indeterminate()),
            }
        }
        Ok(())
    }

    fn enrollment_bytes(&self, binding: &enrollment::EnrollmentBinding) -> Vec<u8> {
        #[derive(Serialize)]
        struct Record<'a> {
            schema: &'static str,
            operation_id: &'a str,
            #[serde(flatten)]
            binding: &'a enrollment::EnrollmentBinding,
        }
        serde_json::to_vec(&Record {
            schema: "vlite.reader-enrollment-binding/1",
            operation_id: &self.creator,
            binding,
        })
        .expect("a plain record serializes")
    }

    pub(super) fn record_enrollment(
        &self,
        ops: &Operations,
        fence: &Fence,
        verified: &VerifiedEnrollment,
    ) -> Result<(), ApiError> {
        if self.creator != self.operation {
            return Err(enrollment_unproven());
        }
        let bytes = self.enrollment_bytes(verified.binding());
        let name = format!("{}enrollment.json", self.root);
        ops.holds(&self.operation, fence)?;
        match ops.store.put(&name, &bytes, Cond::Create) {
            Ok(_) => return Ok(()),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
            Err(_) => return Err(unavailable()),
        }
        match ops.store.get(&name, MAX_BYTES) {
            Ok(blob) if blob.bytes == bytes => Ok(()),
            Ok(_) => Err(conflict(
                "reader_materialization_conflict",
                "the recorded reader enrollment binds this generation differently",
            )),
            Err(StoreError::TooLarge) => Err(state_invalid()),
            Err(_) => Err(indeterminate()),
        }
    }

    /// Only an invocation about to create the app may establish the witness.
    /// On recovery the old authority observation is historical, never a
    /// substitute for verifying the current claim and first head.
    pub(super) fn confirm_enrollment(
        &self,
        ops: &Operations,
        verified: &VerifiedEnrollment,
        establish: Option<&Fence>,
    ) -> Result<(), ApiError> {
        const SCHEMA: &str = "vlite.reader-enrollment-witness/1";
        let changed = || {
            conflict(
                "reader_materialization_conflict",
                "the original reader enrollment or its materialization changed",
            )
        };
        // An update owns its intent, never a second enrollment or witness.
        if establish.is_some() && self.creator != self.operation {
            return Err(changed());
        }
        let name = ops.name(&self.creator, "reader-enrollment.json");
        let enrollment = format!("{}enrollment.json", self.root);
        let (bytes, version) = ops.get(&enrollment)?.ok_or_else(changed)?;
        let mut binding = verified.binding().clone();
        let written = if let Some(fence) = establish {
            if bytes != self.enrollment_bytes(&binding) || version.trim().is_empty() {
                return Err(changed());
            }
            let witness = EnrollmentWitness {
                schema: SCHEMA.into(),
                operation_id: self.operation.clone(),
                authority_revision: binding.authority_revision.clone(),
                authority_etag: binding.authority_etag.clone(),
                enrollment_etag: version.clone(),
                enrollment_sha256: sha256_hex(&bytes),
            };
            ops.holds(&self.operation, fence)?;
            ops.create_version(&name, &serde_json::to_vec(&witness).map_err(internal)?)?
        } else {
            None
        };
        let (saved, etag) = ops.get(&name)?.ok_or_else(changed)?;
        let witness: EnrollmentWitness = Operations::parse(&saved)?;
        if witness.schema != SCHEMA
            || witness.operation_id != self.creator
            || etag.trim().is_empty()
            || written.is_some_and(|v| v != etag)
            || version.trim().is_empty()
            || version != witness.enrollment_etag
            || sha256_hex(&bytes) != witness.enrollment_sha256
            || !is_hex(&witness.authority_revision, 32)
            || witness.authority_etag.trim().is_empty()
            || (witness.authority_revision == binding.authority_revision)
                != (witness.authority_etag == binding.authority_etag)
        {
            return Err(changed());
        }
        binding.authority_revision = witness.authority_revision;
        binding.authority_etag = witness.authority_etag;
        if bytes != self.enrollment_bytes(&binding) {
            return Err(changed());
        }
        for (name, expected) in self.objects() {
            same(&ops.get(&name)?.ok_or_else(changed)?.0, expected)?;
        }
        if ops.get(&name)? != Some((saved, etag)) || ops.get(&enrollment)? != Some((bytes, version))
        {
            return Err(changed());
        }
        if let Some(fence) = establish {
            ops.holds(&self.operation, fence)?;
        }
        Ok(())
    }
}

/// `found` must be exactly `ours`; otherwise a well-formed record conflicts
/// and anything else is invalid.
fn same(found: &[u8], ours: &[u8]) -> Result<(), ApiError> {
    if found == ours {
        return Ok(());
    }
    let generation = serde_json::from_slice::<GenerationRecord>(found)
        .is_ok_and(|r| r.schema == GENERATION_SCHEMA);
    let intent =
        serde_json::from_slice::<IntentRecord>(found).is_ok_and(|r| r.schema == INTENT_SCHEMA);
    if generation || intent {
        Err(conflict(
            "reader_materialization_conflict",
            "a recorded reader materialization binds this generation or operation differently",
        ))
    } else {
        Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "reader_materialization_invalid",
            "a recorded reader materialization is invalid",
        ))
    }
}

/// The approval [`Approval::delivery`] a resolution of `profile` (a reader
/// profile document declaring the layout) expects; empty where `profile`
/// declares none.
#[cfg(test)]
pub(super) fn approved_delivery_for_test(profile: &Value) -> BTreeMap<String, String> {
    let body = profile["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["id"] == profile["reader_app_id"])
        .map(|r| &r["body"]);
    let Some(Ok(Some(delivery))) = body.map(aca::reader_delivery) else {
        return BTreeMap::new();
    };
    delivery
        .projections
        .into_iter()
        .filter_map(|(reference, path)| {
            let file = profile["files"]
                .as_array()?
                .iter()
                .find(|f| f["path"] == path.as_str())?;
            Some((
                reference,
                sha256_hex(&serde_json::to_vec(&file["content"]).ok()?),
            ))
        })
        .collect()
}

// ------------------------------------------------- canonical generation

/// The served database the reader template runs (`New-VLiteHaAppTemplate`).
const READER_DATABASE: &str = "/data/reader-a/database.vlite";
const READER_BIND: &str = "0.0.0.0:8080";
const READER_PORT: u16 = 8080;

/// ha-reader-profile-generation: the explicit inputs of one canonical
/// reader input pair. Names, references and public material only: no
/// secret value is an input, so none can be emitted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spec {
    /// Set only for a new encrypted reader. No key bytes enter a profile.
    pub(super) encrypted_operation: Option<String>,
    pub(super) tenant_id: String,
    pub(super) reader_app_id: String,
    pub(super) environment_id: String,
    pub(super) location: String,
    pub(super) endpoint: String,
    pub(super) audience: String,
    /// `repo@sha256:<64 hex>`.
    pub(super) image: String,
    /// The one generation `N >= 1` of the existing `<prefix>-g<N>` secrets
    /// the reader layout projects ([`aca::READER_PROJECTIONS`]).
    pub(super) generation: u64,
    /// The existing ACA secret holding the reader's startup token: what
    /// `VLITE_AUTH_TOKEN` references, or with `projection_deployment_id`
    /// exactly the layout's `backend-token-g<N>`.
    pub(super) token_secret_ref: String,
    /// `Some(deployment ID)` emits the current template's form
    /// (R-WAUTH-READER-ADOPTION): the startup token's own Secret volume and
    /// `--token-file`, no `VLITE_AUTH_TOKEN`, and the projection-witness
    /// binding for this deployment, the reader app's name and `generation`.
    /// `None` emits the pre-W-AUTH form.
    pub(super) projection_deployment_id: Option<String>,
    pub(super) min_replicas: u32,
    pub(super) max_replicas: u32,
    pub(super) cpu: f64,
    pub(super) memory: String,
    /// `reader.json`.
    pub(super) capacity_bytes: u64,
    pub(super) staleness_bound_ms: u64,
    pub(super) reader_poll_interval_ms: u64,
    /// `trust.json`.
    pub(super) s_ctl_ms: u64,
    pub(super) poll_interval_ms: u64,
    pub(super) skew_ms: u64,
    pub(super) max_lifetime_ms: u64,
    pub(super) readiness_propagation_ms: u64,
    /// The control-state object under the tenant's record-bound control
    /// projection (`archive.control_projection`).
    pub(super) control_object: String,
    /// The tenant's authoritative record: the archive target names exactly
    /// its archive, the control target exactly its `control_projection`.
    pub(super) archive: Archive,
    /// ha-reader-identity-contract: the reader's own user-assigned identity,
    /// declared on the body and named by both storage targets. Must be none
    /// of `archive.writer_identities`.
    pub(super) identity: Identity,
    /// The gateway's public key bundle (public material only).
    pub(super) public_keys: Value,
}

/// A generated pair: the exact bytes to retain, never re-serialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Generated {
    pub(super) profile: Vec<u8>,
    pub(super) scaling: Vec<u8>,
}

/// ha-reader-profile-generation: the one canonical `vlite.reader-profile/1`
/// and `vlite.reader-scaling/1` for `spec`, pure and deterministic.
///
/// Separate from `deploy/azure-container-apps/ha/templates.ps1`'s
/// `New-VLiteHaAppTemplate` by design: that deployment template carries
/// inline secret values, a `command`, HTTP scale rules, extra ingress keys
/// and shared control-state trust, none of which a reader profile may hold.
/// This emits only what [`resolve`] accepts: the template's reader command
/// line and reader layout, either as they were before W-AUTH (batch 74;
/// [`aca::reader_layout`], the token from `VLITE_AUTH_TOKEN`) or, with
/// [`Spec::projection_deployment_id`], as the current template emits them
/// ([`aca::reader_token_layout`], `--token-file` and the projection-witness
/// binding; R-WAUTH-READER-ADOPTION);
/// `managedEnvironmentId` (its spelling, once), the token as a secret
/// reference, internal ingress, manual scaling and the five projected files,
/// each at its projected path.
///
/// A declaration, not an approval or a source: it emits no [`Approval`]
/// (the controller's), materializes no secret and proves nothing about
/// what the named secrets hold; resolution remains the only authority and
/// production adapters still refuse delivery (`reader_secret_source_unproven`).
pub(super) fn generate(spec: &Spec) -> Result<Generated, ApiError> {
    if spec.encrypted_operation.is_some()
        && spec.control_object != seed::custody::runtime::CONTROL_OBJECT
    {
        return Err(projection_mismatch());
    }
    if spec.encrypted_operation.is_some() && spec.projection_deployment_id.is_none() {
        return Err(role_unsafe(
            "encrypted readers require projection binding and a startup token file",
        ));
    }
    if !aca::reader_generation(spec.generation) {
        return Err(profile_invalid(
            "the reader secret generation starts at 1 and its secret names fit the supported bound",
        ));
    }
    if !pinned(&spec.image) {
        return Err(role_unsafe(
            "the reader image must be pinned by sha256 digest",
        ));
    }
    if !aca::secret_name(&spec.token_secret_ref) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "reader_credential_unresolved",
            "the reader needs VLITE_AUTH_TOKEN from a valid container app secret reference",
        ));
    }
    let projected = |prefix: &str| format!("{prefix}-g{}", spec.generation);
    if aca::READER_PROJECTIONS
        .iter()
        .any(|(prefix, _)| projected(prefix) == spec.token_secret_ref)
    {
        return Err(role_unsafe(
            "the reader token must not reference a projected file's secret",
        ));
    }
    if let Some(deployment) = &spec.projection_deployment_id {
        if spec.token_secret_ref != projected(aca::READER_TOKEN_PREFIX) {
            return Err(credential_unresolved());
        }
        let app = spec.reader_app_id.rsplit('/').next().unwrap_or_default();
        let generation = spec.generation.to_string();
        let declared = crate::server::secret_projection::SecretProjection::declared(|name| {
            aca::READER_PROJECTION_ENV
                .iter()
                .zip([deployment.as_str(), app, "reader", &generation])
                .find(|(key, _)| **key == name)
                .map(|(_, value)| value.to_owned())
        });
        if !matches!(declared, Ok(Some(_))) {
            return Err(profile_invalid(
                "the reader's projection binding needs a canonical deployment ID and a lowercase reader app name",
            ));
        }
    }
    if spec.min_replicas == 0 || spec.min_replicas > spec.max_replicas {
        return Err(scaling_invalid(
            "reader replicas must satisfy 1 <= min_replicas <= max_replicas",
        ));
    }
    if !spec.identity.valid() {
        return Err(profile_invalid(
            "the reader identity must be a user-assigned identity resource ID and its lowercase GUID client ID",
        ));
    }
    let writers = &spec.archive.writer_identities;
    if writers.is_empty() || !writers.iter().all(Identity::valid) {
        return Err(conflict(
            "reader_identity_unanchored",
            "the tenant's writer identities are not known as user-assigned identities, so the reader identity cannot be shown distinct",
        ));
    }
    if writers.iter().any(|writer| spec.identity.shares(writer)) {
        return Err(shared());
    }
    let path = |prefix: &str| {
        let (_, file) = aca::READER_PROJECTIONS
            .iter()
            .find(|(p, _)| *p == prefix)
            .expect("a reader layout projection");
        format!("{}/{file}", aca::READER_SECRET_MOUNT)
    };
    let (apply, trust, target, keys, control) = (
        path("reader-config"),
        path("backend-trust"),
        path("archive-target"),
        path("verify"),
        path("control-target"),
    );
    let archive = &spec.archive;
    let bound = archive
        .control_projection
        .as_ref()
        .ok_or_else(projection_unbound)?;
    let storage_at = |(account, container, coordination, prefix): Location<'_>| {
        let mut storage = serde_json::json!({
            "account": account,
            "container": container,
            "prefix": prefix,
            "auth": "managed_identity",
            "client_id": spec.identity.client_id
        });
        if let Some(coordination) = coordination {
            storage["coordination_container"] = Value::from(coordination);
        }
        storage
    };
    let storage = storage_at(archive_at(archive));
    // The control target is the record-bound projection, never the archive.
    let control_storage = storage_at(bound_at(bound));
    let mut assigned = serde_json::Map::new();
    assigned.insert(spec.identity.resource_id.clone(), serde_json::json!({}));
    let mut args = vec![
        READER_DATABASE,
        "--serve-mode",
        "reader",
        "--bind",
        READER_BIND,
        "--allow-remote",
        "--gateway-trust-file",
        trust.as_str(),
    ];
    let ((volumes, mounts), env) = match &spec.projection_deployment_id {
        None => (
            aca::reader_layout(spec.generation),
            serde_json::json!([{"name": "VLITE_AUTH_TOKEN", "secretRef": spec.token_secret_ref}]),
        ),
        Some(deployment) => {
            args.extend(["--token-file", aca::READER_TOKEN_FILE]);
            let app = spec.reader_app_id.rsplit('/').next().unwrap_or_default();
            let generation = spec.generation.to_string();
            let values = [deployment.as_str(), app, "reader", &generation];
            let mut env: Vec<Value> = aca::READER_PROJECTION_ENV
                .iter()
                .zip(values)
                .map(|(name, value)| serde_json::json!({"name": name, "value": value}))
                .collect();
            if let Some(op) = &spec.encrypted_operation {
                let key = key_reference(op, &spec.tenant_id, &spec.reader_app_id)?;
                env.push(json!({"name":"VLITE_ENCRYPTION_KEY_HEX", "secretRef":key}));
            }
            (aca::reader_token_layout(spec.generation), Value::Array(env))
        }
    };
    args.extend(["--reader-apply-file", apply.as_str()]);
    let body = serde_json::json!({
        "location": spec.location,
        "identity": {"type": "UserAssigned", "userAssignedIdentities": assigned},
        "properties": {
            "managedEnvironmentId": spec.environment_id,
            "configuration": {
                "activeRevisionsMode": "Single",
                "ingress": {"external": false, "targetPort": READER_PORT, "allowInsecure": false}
            },
            "template": {
                "containers": [{
                    "name": "vlite",
                    "image": spec.image,
                    "args": args,
                    "env": env,
                    "resources": {"cpu": spec.cpu, "memory": spec.memory},
                    "volumeMounts": mounts
                }],
                "scale": {"minReplicas": spec.min_replicas, "maxReplicas": spec.max_replicas},
                "volumes": volumes
            }
        }
    });
    let profile = serde_json::json!({
        "schema": PROFILE_SCHEMA,
        "tenant_id": spec.tenant_id,
        "reader_app_id": spec.reader_app_id,
        "environment_id": spec.environment_id,
        "endpoint": spec.endpoint,
        "audience": spec.audience,
        "resources": [
            {"id": spec.environment_id, "ownership": "verified", "body": {"location": spec.location}},
            {"id": spec.reader_app_id, "ownership": "owned", "body": body}
        ],
        "files": [
            {"path": apply, "kind": "reader_apply", "content": {
                "target_file": target,
                "follower_dir": aca::READER_DATA_MOUNT,
                "capacity_bytes": spec.capacity_bytes,
                "staleness_bound_ms": spec.staleness_bound_ms,
                "poll_interval_ms": spec.reader_poll_interval_ms,
                "isolated_pins": true
            }},
            {"path": trust, "kind": "gateway_trust", "content": {
                "audience": spec.audience,
                "public_key_bundle_file": keys,
                "control_projection": {
                    "store": {"target_file": control, "object": spec.control_object},
                    "tenant": spec.tenant_id
                },
                "s_ctl_ms": spec.s_ctl_ms,
                "poll_interval_ms": spec.poll_interval_ms,
                "skew_ms": spec.skew_ms,
                "max_lifetime_ms": spec.max_lifetime_ms,
                "readiness_propagation_ms": spec.readiness_propagation_ms
            }},
            {"path": target, "kind": "storage_target", "content": storage},
            {"path": keys, "kind": "public_key_bundle", "content": spec.public_keys},
            {"path": control, "kind": "storage_target", "content": control_storage}
        ]
    });
    let scaling = serde_json::json!({
        "schema": SCALING_SCHEMA,
        "reader_app_id": spec.reader_app_id,
        "min_replicas": spec.min_replicas,
        "max_replicas": spec.max_replicas
    });
    let bytes = |value: &Value| {
        serde_json::to_vec(value)
            .map_err(|_| profile_invalid("the reader profile could not be serialized"))
    };
    Ok(Generated {
        profile: bytes(&profile)?,
        scaling: bytes(&scaling)?,
    })
}

/// DD-009 generation never silently emits the legacy config without a target.
/// CR-S4-1 also requires the trusted profile selection to dispatch here.
pub(super) fn generate_dd009(
    spec: &Spec,
    verified: &VerifiedEnrollment,
) -> Result<Generated, ApiError> {
    with_enrollment(generate(spec)?, &spec.archive.prefix, verified)
}

fn with_enrollment(
    mut generated: Generated,
    prefix: &str,
    verified: &VerifiedEnrollment,
) -> Result<Generated, ApiError> {
    let bytes = retained_archive_target(&generated.profile)?;
    if prefix != verified.target().authority_prefix
        || sha256_hex(&bytes) != verified.target().archive_target_sha256
    {
        return Err(enrollment_unproven());
    }
    let mut profile: Value = serde_json::from_slice(&generated.profile)
        .map_err(|_| profile_invalid("the reader profile is invalid"))?;
    let apply = profile["files"]
        .as_array_mut()
        .and_then(|files| files.iter_mut().find(|file| file["kind"] == "reader_apply"))
        .expect("the generated profile has an apply file");
    apply["content"]["enrollment_target"] =
        serde_json::to_value(verified.target()).expect("a plain target serializes");
    generated.profile = serde_json::to_vec(&profile)
        .map_err(|_| profile_invalid("the reader profile could not be serialized"))?;
    Ok(generated)
}

fn require_enrollment(target: Option<&EnrollmentTarget>) -> Result<&EnrollmentTarget, ApiError> {
    let target = target.ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "reader_enrollment_required",
            "the DD-009 reader profile requires an explicitly versioned strict enrollment target",
        )
    })?;
    if target.schema != EnrollmentTarget::SCHEMA {
        return Err(profile_invalid(
            "the strict reader enrollment schema version is unsupported",
        ));
    }
    Ok(target)
}

fn enrollment_unproven() -> ApiError {
    conflict(
        "reader_enrollment_unproven",
        "the retained reader enrollment differs from authenticated enrollment",
    )
}

/// `repo@sha256:<64 hex>`, the repository without whitespace or controls.
fn pinned(image: &str) -> bool {
    image.split_once("@sha256:").is_some_and(|(repo, digest)| {
        !repo.is_empty()
            && !repo.chars().any(|c| c.is_whitespace() || c.is_control())
            && is_hex(digest, 64)
    })
}

// ------------------------------------------------------------ documents

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileDoc {
    schema: String,
    tenant_id: String,
    reader_app_id: String,
    environment_id: String,
    /// The approved origin, pinned before dispatch even for an internal ACA app.
    endpoint: String,
    audience: String,
    resources: Vec<Value>,
    files: Vec<FileDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDoc {
    path: String,
    kind: FileKind,
    content: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScalingDoc {
    #[allow(dead_code)]
    schema: String,
    reader_app_id: String,
    min_replicas: u32,
    max_replicas: u32,
}

/// `ReaderApplyConfig`, with paths as POSIX text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyFile {
    target_file: String,
    #[serde(default)]
    shared_key_file: Option<String>,
    follower_dir: String,
    capacity_bytes: u64,
    staleness_bound_ms: u64,
    poll_interval_ms: u64,
    #[serde(default)]
    isolated_pins: bool,
    #[serde(default)]
    enrollment_target: Option<EnrollmentTarget>,
}

/// `gateway_trust::TrustFile`, with paths as POSIX text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustDoc {
    audience: String,
    public_key_bundle_file: String,
    #[serde(default)]
    control_state: Option<Value>,
    #[serde(default)]
    control_projection: Option<ProjectionDoc>,
    s_ctl_ms: u64,
    poll_interval_ms: u64,
    skew_ms: u64,
    max_lifetime_ms: u64,
    readiness_propagation_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectionDoc {
    store: Source,
    tenant: String,
}

/// Bounded, duplicate-key-free, versioned, then typed. serde's own error
/// text is never returned: it can quote input.
fn document<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    max: usize,
    schemas: &[&str],
    error: fn(&'static str) -> ApiError,
) -> Result<T, ApiError> {
    if bytes.len() > max {
        return Err(error("the reader input document is too large"));
    }
    let UniqueJson(value) = serde_json::from_slice(bytes)
        .map_err(|_| error("the reader input is not a JSON document without duplicate keys"))?;
    if !value
        .get("schema")
        .and_then(Value::as_str)
        .is_some_and(|s| schemas.contains(&s))
    {
        return Err(error("the reader input schema version is unsupported"));
    }
    serde_json::from_value(value).map_err(|_| error("the reader input does not match its schema"))
}

// ------------------------------------------------------------- the app

/// What the reader container runs, as checked.
struct Process {
    database: String,
    apply_file: String,
    trust_file: String,
    /// From `VLITE_AUTH_TOKEN`'s secret reference, or (with `token_file`)
    /// from the delivery's startup token volume once that is resolved.
    token_secret_ref: String,
    key_secret_ref: Option<String>,
    /// `--token-file` at [`aca::READER_TOKEN_FILE`] (the current template).
    token_file: bool,
    /// The declared projection-witness binding: `(deployment, app name, generation)`.
    binding: Option<(String, String, u32)>,
}

/// The container keys a reader may set; anything else (`command`, `Args`
/// or another-case twins, …) could change what runs. `volumeMounts` may
/// only be the reader layout's ([`aca::reader_delivery`]).
const CONTAINER_KEYS: [&str; 7] = [
    "name",
    "image",
    "args",
    "env",
    "resources",
    "probes",
    "volumeMounts",
];
const INGRESS_KEYS: [&str; 3] = ["external", "targetPort", "allowInsecure"];

fn app(body: &Value, doc: &ProfileDoc, min: u32, max: u32) -> Result<Process, ApiError> {
    // `environmentId` (the Rust profiles) or `managedEnvironmentId` (the
    // reader template, `New-VLiteHaReaderTemplate`): exactly one of them,
    // each spelled exactly ([`get`]), naming the profile's environment.
    let named = [
        get(body, &["properties", "environmentId"])?,
        get(body, &["properties", "managedEnvironmentId"])?,
    ];
    let environment = match named {
        [Some(id), None] | [None, Some(id)] => id.as_str(),
        _ => None,
    };
    if environment != Some(doc.environment_id.as_str()) {
        return Err(mismatch("the reader app runs in another environment"));
    }
    let template = |key| get(body, &["properties", "template", key]);
    let container = match template("containers")?.and_then(Value::as_array) {
        Some(containers) if containers.len() == 1 => containers[0].as_object(),
        _ => None,
    }
    .ok_or_else(|| role_unsafe("a reader app runs exactly one container"))?;
    if !template("initContainers")?.is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)) {
        return Err(role_unsafe("a reader app runs no init containers"));
    }
    if container
        .keys()
        .any(|key| !CONTAINER_KEYS.contains(&key.as_str()))
    {
        return Err(role_unsafe(
            "the reader container may set only name, image, args, env, resources, probes and the reader layout's volumeMounts",
        ));
    }
    if !container
        .get("image")
        .and_then(Value::as_str)
        .is_some_and(pinned)
    {
        return Err(role_unsafe(
            "the reader image must be pinned by sha256 digest",
        ));
    }
    let (mut process, port) = args(container.get("args"))?;
    let (reference, key, binding) = token(container.get("env"))?;
    process.binding = binding;
    process.key_secret_ref = key;
    match (process.token_file, reference) {
        // The delivery's token volume supplies it (`resolve_profile`).
        (true, None) => {}
        (false, Some(reference)) if aca::secret_name(&reference) => {
            process.token_secret_ref = reference;
        }
        (true, Some(_)) => {
            return Err(role_unsafe(
                "the reader takes its startup token from exactly one source: the token file or VLITE_AUTH_TOKEN",
            ));
        }
        _ => return Err(credential_unresolved()),
    }

    let ingress = get(body, &["properties", "configuration", "ingress"])?
        .and_then(Value::as_object)
        .ok_or_else(|| endpoint_invalid("the reader app needs internal ingress"))?;
    let private = ingress
        .keys()
        .all(|key| INGRESS_KEYS.contains(&key.as_str()))
        && ingress.get("external") == Some(&Value::Bool(false))
        && matches!(
            ingress.get("allowInsecure"),
            None | Some(Value::Bool(false))
        )
        && ingress.get("targetPort").and_then(Value::as_u64) == Some(u64::from(port));
    if !private {
        return Err(endpoint_invalid(
            "reader ingress must be internal, secure only, and target the reader's bind port",
        ));
    }
    let scale = |key| get(body, &["properties", "template", "scale", key]);
    for (key, want) in [("minReplicas", min), ("maxReplicas", max)] {
        if scale(key)?.and_then(Value::as_u64) != Some(u64::from(want)) {
            return Err(mismatch(
                "the reader app's replica bounds differ from the scaling rule",
            ));
        }
    }
    if !scale("rules")?.is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)) {
        return Err(scaling_invalid("only manual reader scaling is supported"));
    }
    Ok(process)
}

/// The reader role's exact command line: the served database, then
/// `--serve-mode reader`, both reader files, a non-loopback `--bind` and
/// `--allow-remote`, each once. Returns the bind port.
fn args(args: Option<&Value>) -> Result<(Process, u16), ApiError> {
    let unsafe_args =
        || role_unsafe("the reader container arguments must be exactly the reader role's");
    let args: Vec<&str> = args
        .and_then(Value::as_array)
        .ok_or_else(unsafe_args)?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()
        .ok_or_else(unsafe_args)?;
    let (database, rest) = args.split_first().ok_or_else(unsafe_args)?;
    if database.starts_with('-') {
        return Err(unsafe_args());
    }
    let (mut mode, mut apply, mut trust, mut bind, mut token_file, mut remote) =
        (None, None, None, None, None, false);
    let mut rest = rest.iter();
    while let Some(option) = rest.next() {
        let slot = match *option {
            "--allow-remote" if !remote => {
                remote = true;
                continue;
            }
            "--serve-mode" => &mut mode,
            "--reader-apply-file" => &mut apply,
            "--gateway-trust-file" => &mut trust,
            "--bind" => &mut bind,
            "--token-file" => &mut token_file,
            _ => return Err(unsafe_args()),
        };
        if slot
            .replace(*rest.next().ok_or_else(unsafe_args)?)
            .is_some()
        {
            return Err(unsafe_args());
        }
    }
    let (Some("reader"), Some(apply), Some(trust), Some(bind), true) =
        (mode, apply, trust, bind, remote)
    else {
        return Err(unsafe_args());
    };
    // Only the current template's token volume file, never another path.
    if token_file.is_some_and(|file| file != aca::READER_TOKEN_FILE) {
        return Err(unsafe_args());
    }
    let bind: std::net::SocketAddr = bind.parse().map_err(|_| unsafe_args())?;
    if bind.ip().is_loopback() || bind.port() == 0 {
        return Err(role_unsafe(
            "the reader must bind a non-loopback address and a fixed port",
        ));
    }
    Ok((
        Process {
            database: (*database).to_owned(),
            apply_file: apply.to_owned(),
            trust_file: trust.to_owned(),
            token_secret_ref: String::new(),
            key_secret_ref: None,
            token_file: token_file.is_some(),
            binding: None,
        },
        bind.port(),
    ))
}

fn credential_unresolved() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "reader_credential_unresolved",
        "the reader needs its startup token from the reader layout's token file or VLITE_AUTH_TOKEN from a valid container app secret reference",
    )
}

/// Logging, optional token and database key secret references, and the
/// server's complete reader witness (deployment, app, generation) or none.
/// Only canonical names are accepted; duplicates compare case-insensitively.
#[allow(clippy::type_complexity)]
fn token(
    env: Option<&Value>,
) -> Result<
    (
        Option<String>,
        Option<String>,
        Option<(String, String, u32)>,
    ),
    ApiError,
> {
    let unsafe_env = || {
        role_unsafe(
            "the reader environment permits only logging, approved token and database key references and the projection binding, each once",
        )
    };
    let entries = match env {
        None => &[][..],
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(unsafe_env()),
    };
    let mut names = BTreeSet::new();
    let mut reference = None;
    let mut key = None;
    let mut binding = BTreeMap::new();
    for entry in entries {
        let entry = entry
            .as_object()
            .filter(|e| e.len() == 2)
            .ok_or_else(unsafe_env)?;
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(unsafe_env)?;
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(unsafe_env());
        }
        match (name, entry.get("value"), entry.get("secretRef")) {
            ("RUST_LOG" | "VLITE_SLOW_QUERY_MS", Some(Value::String(_)), None) => {}
            ("VLITE_AUTH_TOKEN", None, Some(Value::String(r))) => reference = Some(r.clone()),
            ("VLITE_ENCRYPTION_KEY_HEX", None, Some(Value::String(r))) => key = Some(r.clone()),
            (name, Some(Value::String(value)), None)
                if aca::READER_PROJECTION_ENV.contains(&name) =>
            {
                binding.insert(name, value.clone());
            }
            _ => return Err(unsafe_env()),
        }
    }
    let binding = crate::server::secret_projection::SecretProjection::declared(|name| {
        binding.get(name).cloned()
    })
    .map_err(|_| {
        role_unsafe(
            "the reader's projection binding must set all four VLITE_HA_PROJECTION_* values canonically, or none",
        )
    })?;
    let binding = match binding {
        None => None,
        Some((deployment, app, "reader", generation)) => Some((deployment, app, generation)),
        Some(_) => {
            return Err(role_unsafe(
                "the reader's projection binding must name the reader role",
            ));
        }
    };
    Ok((reference, key, binding))
}

/// Parse the same environment at the value-bearing boundary. Never treat
/// another reference to the token or a projected file as a database key.
pub(super) fn staged_key(
    body: &Value,
    operation: &str,
    tenant: &str,
    app: &str,
) -> Result<Option<String>, ApiError> {
    let (startup, key, binding) = token(body.pointer("/properties/template/containers/0/env"))?;
    if let Some(key) = &key
        && (startup.is_some()
            || binding.is_none()
            || *key != key_reference(operation, tenant, app)?)
    {
        return Err(credential_unresolved());
    }
    Ok(key)
}

// ------------------------------------------------------------ the files

struct ResolvedFiles {
    files: Vec<ProjectedFile>,
    client_id: String,
    staleness_bound_ms: u64,
    capacity_bytes: u64,
    control_object: String,
}

/// Resolves every file the process reads against the retained files: each
/// reference names a retained file of its kind, and every retained file is
/// referenced. The archive target must name exactly `archive`, the control
/// target exactly the record-bound control projection `bound`. Returns
/// them with the one client ID both storage targets name
/// (ha-reader-identity-contract).
fn files(
    doc: &ProfileDoc,
    process: &Process,
    archive: &Archive,
    bound: &ProjectionTarget,
    verified: Option<&VerifiedEnrollment>,
) -> Result<ResolvedFiles, ApiError> {
    if doc.files.len() > MAX_FILES {
        return Err(profile_invalid(
            "the reader profile declares too many files",
        ));
    }
    let mut retained: BTreeMap<&str, (FileKind, &Value)> = BTreeMap::new();
    for file in &doc.files {
        if !posix(&file.path) {
            return Err(unresolved(
                "every reader file path must be absolute POSIX without empty or dot segments",
            ));
        }
        if !file.content.is_object() {
            return Err(profile_invalid(
                "every reader file content must be a JSON object",
            ));
        }
        if serde_json::to_vec(&file.content).map_or(true, |bytes| bytes.len() > MAX_FILE_BYTES) {
            return Err(profile_invalid("a reader file is too large"));
        }
        if retained
            .insert(&file.path, (file.kind, &file.content))
            .is_some()
        {
            return Err(profile_invalid(
                "the reader profile declares a file path twice",
            ));
        }
    }
    let mut files = Files {
        retained,
        used: BTreeSet::new(),
    };

    let apply: ApplyFile = typed(files.take(&process.apply_file, FileKind::ReaderApply)?)?;
    if apply.shared_key_file.is_some() {
        return Err(unresolved("a shared key file is not a reader input"));
    }
    if verified.is_some() {
        require_enrollment(apply.enrollment_target.as_ref())?;
    } else if apply.enrollment_target.is_some() {
        return Err(profile_invalid(
            "strict enrollment requires the explicitly selected DD-009 profile boundary",
        ));
    }
    if !apply.isolated_pins {
        return Err(role_unsafe(
            "a reader must pin sets with isolated pins, never set record writes",
        ));
    }
    let bounded = posix(&apply.follower_dir)
        && (1..=cloud_backup::MAX_DATABASE_BYTES).contains(&apply.capacity_bytes)
        && (1..=gateway_trust::MAX_MS).contains(&apply.staleness_bound_ms)
        && apply.poll_interval_ms > 0
        && apply.poll_interval_ms < apply.staleness_bound_ms;
    if !bounded {
        return Err(profile_invalid(
            "the reader apply configuration is out of bounds",
        ));
    }
    if process.database != format!("{}/reader-a/database.vlite", apply.follower_dir) {
        return Err(profile_invalid(
            "the served database must be the follower's slot A",
        ));
    }
    // Projection must not shadow the writable follower directory or another
    // projected file: no path equal to, above or below another.
    let paths: Vec<&str> = files.retained.keys().copied().collect();
    if paths.iter().any(|path| nested(path, &apply.follower_dir))
        || paths
            .iter()
            .enumerate()
            .any(|(i, a)| paths[i + 1..].iter().any(|b| nested(a, b)))
    {
        return Err(profile_invalid(
            "retained reader files must not nest in each other or the follower directory",
        ));
    }
    let client_id = files.target(&apply.target_file, archive_at(archive), archive_mismatch)?;
    if let Some(verified) = verified {
        let target = require_enrollment(apply.enrollment_target.as_ref())?;
        let content = files.take(&apply.target_file, FileKind::StorageTarget)?;
        let bytes = serde_json::to_vec(content)
            .map_err(|_| profile_invalid("the reader archive target is invalid"))?;
        if target.archive_target_sha256 != sha256_hex(&bytes)
            || target.authority_prefix != archive.prefix
        {
            return Err(profile_invalid(
                "the strict enrollment target does not bind the exact reader archive target",
            ));
        }
        target
            .validate_bytes(&bytes)
            .map_err(|_| profile_invalid("the strict reader enrollment target is invalid"))?;
        if target != verified.target() {
            return Err(enrollment_unproven());
        }
    }

    let trust: TrustDoc = typed(files.take(&process.trust_file, FileKind::GatewayTrust)?)?;
    if trust.control_state.is_some() {
        return Err(role_unsafe(
            "a reader reads its tenant's control projection, never the shared control state",
        ));
    }
    let projection = trust
        .control_projection
        .ok_or_else(|| profile_invalid("the reader gateway trust needs a control projection"))?;
    let bounded = [
        trust.s_ctl_ms,
        trust.poll_interval_ms,
        trust.skew_ms,
        trust.max_lifetime_ms,
        trust.readiness_propagation_ms,
    ]
    .iter()
    .all(|ms| *ms <= gateway_trust::MAX_MS)
        && trust.poll_interval_ms > 0
        && trust.poll_interval_ms < trust.s_ctl_ms
        && trust.max_lifetime_ms > 0;
    if !bounded || !text(&trust.audience) || projection.store.validate().is_err() {
        return Err(profile_invalid("the reader gateway trust is invalid"));
    }
    if trust.audience != doc.audience || projection.tenant != doc.tenant_id {
        return Err(mismatch(
            "the reader gateway trust names another audience or tenant",
        ));
    }
    if projection.store.shared_key_file.is_some() {
        return Err(unresolved("a shared key file is not a reader input"));
    }
    // An installed writer publishes only this object, even if a reader
    // approval names a different valid object in the same container.
    if process.key_secret_ref.is_some()
        && projection.store.object != seed::custody::runtime::CONTROL_OBJECT
    {
        return Err(projection_mismatch());
    }
    let store = projection
        .store
        .target_file
        .to_str()
        .ok_or_else(|| unresolved("a reader file reference is not a POSIX path"))?;
    if files.target(store, bound_at(bound), projection_mismatch)? != client_id {
        return Err(mismatch(
            "both reader storage targets must name the reader's one managed identity client ID",
        ));
    }
    let bundle = files.take(&trust.public_key_bundle_file, FileKind::PublicKeyBundle)?;
    let policy = Policy {
        audience: trust.audience.clone(),
        tenant: None,
        skew_ms: trust.skew_ms,
        max_lifetime_ms: trust.max_lifetime_ms,
        minimum_generation: 1,
    };
    let bytes = serde_json::to_vec(bundle)
        .map_err(|_| profile_invalid("the reader public key bundle is invalid"))?;
    Verifier::from_bundle(&bytes, policy)
        .map_err(|_| profile_invalid("the reader public key bundle is invalid"))?;

    if files.used.len() != files.retained.len() {
        return Err(unresolved("every retained reader file must be referenced"));
    }
    // The delivery slice, once every reference resolved: each role reads
    // its own projected secret file (the archive and control targets are
    // distinct files), and the follower directory is the replica-local
    // EmptyDir, never a projected or shared path.
    projected(&process.apply_file, "reader.json")?;
    projected(&process.trust_file, "trust.json")?;
    projected(&apply.target_file, "archive-target.json")?;
    projected(store, "control-target.json")?;
    projected(&trust.public_key_bundle_file, "public-keys.json")?;
    let data = aca::READER_DATA_MOUNT;
    if apply.follower_dir != data
        && !apply
            .follower_dir
            .strip_prefix(data)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return Err(undelivered(
            "the reader follower directory must be on its replica-local data volume",
        ));
    }
    files
        .retained
        .into_iter()
        .map(|(path, (kind, content))| {
            let bytes = serde_json::to_vec(content)
                .map_err(|_| profile_invalid("a reader file is invalid"))?;
            Ok(ProjectedFile {
                path: path.to_owned(),
                kind,
                bytes,
            })
        })
        .collect::<Result<_, _>>()
        .map(|files| ResolvedFiles {
            files,
            client_id,
            staleness_bound_ms: apply.staleness_bound_ms,
            capacity_bytes: apply.capacity_bytes,
            control_object: projection.store.object,
        })
}

struct Files<'a> {
    retained: BTreeMap<&'a str, (FileKind, &'a Value)>,
    used: BTreeSet<&'a str>,
}

/// A storage location: account, container, coordination container, prefix.
type Location<'a> = (&'a str, &'a str, Option<&'a str>, &'a str);

fn archive_at(archive: &Archive) -> Location<'_> {
    (
        &archive.account,
        &archive.container,
        archive.coordination_container.as_deref(),
        &archive.prefix,
    )
}

fn bound_at(bound: &ProjectionTarget) -> Location<'_> {
    (
        &bound.account,
        &bound.container,
        bound.coordination_container.as_deref(),
        &bound.prefix,
    )
}

impl<'a> Files<'a> {
    fn take(&mut self, path: &str, kind: FileKind) -> Result<&'a Value, ApiError> {
        match self.retained.get_key_value(path) {
            Some((path, (found, content))) if *found == kind => {
                self.used.insert(path);
                Ok(content)
            }
            _ => Err(unresolved(
                "a reader file reference does not resolve to a retained file of its kind",
            )),
        }
    }

    /// A storage target the reader reaches with its managed identity at the
    /// account's default endpoint (no shared key, no custom endpoint), at
    /// exactly the trusted location `at` (else `elsewhere`). Returns the
    /// identity's client ID, which it must name
    /// (ha-reader-identity-contract).
    fn target(
        &mut self,
        path: &str,
        at: Location<'_>,
        elsewhere: fn() -> ApiError,
    ) -> Result<String, ApiError> {
        let target: cloud_backup::Target = typed(self.take(path, FileKind::StorageTarget)?)?;
        let client_id = target.client_id.clone().filter(|id| lower_guid(id));
        if target.validate().is_err()
            || target.auth != AuthMode::ManagedIdentity
            || target.endpoint.is_some()
            || client_id.is_none()
        {
            return Err(profile_invalid(
                "a reader storage target must use managed identity, named by its lowercase canonical GUID client ID, at the default endpoint",
            ));
        }
        let named = (
            target.account.as_str(),
            target.container.as_str(),
            target.coordination_container.as_deref(),
            target.prefix.as_str(),
        );
        if named != at {
            return Err(elsewhere());
        }
        Ok(client_id.unwrap_or_default())
    }
}

/// The delivery slice: a role's file is read at its projection in the
/// reader layout ([`aca::READER_PROJECTIONS`]), never anywhere else.
fn projected(path: &str, file: &str) -> Result<(), ApiError> {
    let at = path
        .strip_prefix(aca::READER_SECRET_MOUNT)
        .and_then(|rest| rest.strip_prefix('/'));
    if at != Some(file) {
        return Err(undelivered(
            "each reader file must be read at its role's projected secret file",
        ));
    }
    Ok(())
}

/// Whether one POSIX path is equal to, or an ancestor or descendant of,
/// another (by whole segments).
fn nested(a: &str, b: &str) -> bool {
    let below = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('/'))
    };
    a == b || below(a, b) || below(b, a)
}

/// A canonical 8-4-4-4-12 hexadecimal GUID.
pub(super) fn guid(v: &str) -> bool {
    v.len() == 36
        && v.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// A canonical GUID in lowercase, the spelling the deployment templates
/// require for a managed identity client ID.
fn lower_guid(v: &str) -> bool {
    guid(v) && !v.bytes().any(|b| b.is_ascii_uppercase())
}

/// A user-assigned managed identity ARM resource ID:
/// `/subscriptions/{s}/resourceGroups/{g}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/{n}`,
/// fixed segments in any letter case. The subscription and resource group
/// follow `resource_id::parse`'s grammar (a GUID; the ASCII subset of ARM's
/// group rule), checked through that parser on the same scope. The name
/// follows ARM's `userAssignedIdentities` rule: 3-128 letters, digits,
/// hyphens and underscores, starting with a letter or digit (ASCII only).
pub(super) fn user_assigned(id: &str) -> bool {
    const FIXED: [(usize, &str); 5] = [
        (1, "subscriptions"),
        (3, "resourceGroups"),
        (5, "providers"),
        (6, "Microsoft.ManagedIdentity"),
        (7, "userAssignedIdentities"),
    ];
    let segments: Vec<&str> = id.split('/').collect();
    id.len() <= 512
        && segments.len() == 9
        && segments[0].is_empty()
        && FIXED
            .iter()
            .all(|(i, name)| segments[*i].eq_ignore_ascii_case(name))
        && resource_id::parse(&format!(
            "/subscriptions/{}/resourceGroups/{}/providers/Microsoft.App/managedEnvironments/scope",
            segments[2], segments[4]
        ))
        .is_some()
        && identity_name(segments[8])
}

/// ARM's `userAssignedIdentities` name rule, ASCII only.
fn identity_name(v: &str) -> bool {
    let b = v.as_bytes();
    (3..=128).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(c))
}

/// The one user-assigned identity the body declares, exactly
/// `{"type":"UserAssigned","userAssignedIdentities":{<id>:{}}}`
/// (ha-reader-identity-contract). Anything else, including a system-assigned
/// identity, a second identity or none, is refused: the reader's storage
/// targets name one identity and nothing else may stand beside it.
pub(super) fn identity(body: &Value) -> Result<String, ApiError> {
    let bad = || {
        profile_invalid(
            "a reader profile must declare exactly one user-assigned managed identity and no other",
        )
    };
    let declared = get(body, &["identity"])?
        .and_then(Value::as_object)
        .ok_or_else(bad)?;
    let one = (declared.len() == 2)
        .then(|| declared.get("type"))
        .flatten()
        .filter(|t| t.as_str() == Some("UserAssigned"))
        .and_then(|_| declared.get("userAssignedIdentities"))
        .and_then(Value::as_object)
        .filter(|ids| ids.len() == 1)
        .and_then(|ids| ids.iter().next())
        .filter(|(id, value)| {
            user_assigned(id) && value.as_object().is_some_and(serde_json::Map::is_empty)
        })
        .ok_or_else(bad)?;
    Ok(one.0.clone())
}

fn shared() -> ApiError {
    conflict(
        "reader_identity_shared",
        "a reader managed identity must be none of the tenant's writer identities",
    )
}

fn archive_mismatch() -> ApiError {
    conflict(
        "reader_archive_mismatch",
        "the reader archive target must name exactly the tenant's writer archive",
    )
}

fn projection_unbound() -> ApiError {
    conflict(
        "reader_projection_unbound",
        "the tenant's record binds no control projection, so the reader's control target cannot be bound",
    )
}

fn projection_mismatch() -> ApiError {
    conflict(
        "reader_projection_mismatch",
        "the reader control target must name exactly the tenant's record-bound control projection",
    )
}

fn typed<T: serde::de::DeserializeOwned>(content: &Value) -> Result<T, ApiError> {
    serde_json::from_value(content.clone())
        .map_err(|_| profile_invalid("a reader file does not match its schema"))
}

/// An absolute POSIX path without empty, `.` or `..` segments, whitespace,
/// control characters or backslashes.
fn posix(path: &str) -> bool {
    path.len() <= 1024
        && path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/')
                .all(|s| !s.is_empty() && s != "." && s != "..")
        })
        && !path
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
}

// ---------------------------------------------------------- the endpoint

/// This is a prediction for the journal, not permission to use an address.
/// The operation-specific app name is also checked by `key_reference`.
fn internal_endpoint(
    doc: &ProfileDoc,
    body: &Value,
    environment: &Value,
) -> Result<bool, ApiError> {
    let Some(domain) = get(environment, &["properties", "defaultDomain"])?.and_then(Value::as_str)
    else {
        return Ok(false);
    };
    let Some(location) = get(body, &["location"])?.and_then(Value::as_str) else {
        return Ok(false);
    };
    let name = doc.reader_app_id.rsplit('/').next().unwrap_or_default();
    Ok(
        get(environment, &["location"])?.and_then(Value::as_str) == Some(location)
            && aca_host(name, location, domain)
                .is_some_and(|fqdn| doc.endpoint == format!("https://{fqdn}")),
    )
}

pub(super) fn aca_host(name: &str, location: &str, domain: &str) -> Option<String> {
    let (label, suffix) = domain.split_once('.')?;
    if !location.starts_with(|c: char| c.is_ascii_lowercase())
        || !location
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        || label.is_empty()
        || suffix != format!("{location}.azurecontainerapps.io")
    {
        return None;
    }
    Served::internal_fqdn(name, &format!("{name}.internal.{domain}"))
}

/// An explicit `https` origin: a lowercase DNS name of at least two labels
/// (never an IP literal or a generated Container Apps name) and an optional
/// non-default port. No path, query, fragment, user info or wildcard.
fn endpoint(value: &str) -> Result<(), ApiError> {
    let bad = || {
        endpoint_invalid(
            "the reader endpoint must be an https origin: a lowercase DNS name and an optional non-default port",
        )
    };
    let origin = value.strip_prefix("https://").ok_or_else(bad)?;
    let (host, port) = match origin.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (origin, None),
    };
    if let Some(port) = port {
        let number =
            (!port.starts_with('0') && port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit()))
                .then(|| port.parse::<u32>().ok())
                .flatten();
        if !number.is_some_and(|n| (1..=65_535).contains(&n) && n != 443) {
            return Err(bad());
        }
    }
    let labels: Vec<&str> = host.split('.').collect();
    let dns = host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.bytes().any(|b| b.is_ascii_lowercase()));
    if !dns {
        return Err(bad());
    }
    if host == "azurecontainerapps.io" || host.ends_with(".azurecontainerapps.io") {
        return Err(endpoint_invalid(
            "a generated Container Apps hostname is not an explicit reader endpoint",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------- helpers

/// The value at `path`; every key on it must be spelled exactly and without
/// another-case twin, as ARM may read either.
fn get<'a>(mut value: &'a Value, path: &[&str]) -> Result<Option<&'a Value>, ApiError> {
    for key in path {
        let Value::Object(map) = value else {
            return Ok(None);
        };
        let mut spelled = map.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key));
        value = match (spelled.next(), spelled.next()) {
            (None, _) => return Ok(None),
            (Some((k, v)), None) if k.as_str() == *key => v,
            _ => {
                return Err(profile_invalid(
                    "a reader profile body spells a key the schema reads in another letter case",
                ));
            }
        };
    }
    Ok(Some(value))
}

fn profile_invalid(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_profile_invalid", message)
}

fn scaling_invalid(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_scaling_invalid", message)
}

fn endpoint_invalid(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_endpoint_invalid", message)
}

fn role_unsafe(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_role_unsafe", message)
}

fn unresolved(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_file_unresolved", message)
}

fn undelivered(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_file_undelivered", message)
}

fn mismatch(message: &'static str) -> ApiError {
    conflict("reader_input_binding_mismatch", message)
}

pub(super) fn approval_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "reader_approval_unavailable",
        "no controller approval of these reader inputs is available",
    )
}

fn unapproved() -> ApiError {
    conflict(
        "reader_profile_unapproved",
        "the reader inputs differ from the controller's approval",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::Memory;
    use crate::server::principal_envelope;
    use serde_json::json;
    use std::sync::Arc;

    fn resolve(
        loaded: &Loaded,
        writer_apps: &[String],
        archive: Option<&Archive>,
        approval: Option<&Approval>,
    ) -> Result<Resolved, ApiError> {
        super::resolve(legacy_for_test(), loaded, writer_apps, archive, approval)
    }

    fn resolve_dd009(
        loaded: &Loaded,
        writer_apps: &[String],
        archive: Option<&Archive>,
        approval: Option<&Approval>,
    ) -> Result<Resolved, ApiError> {
        let (env, _, bytes) = enrollment::tests::fixture();
        let verified =
            enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
        super::resolve_dd009(loaded, writer_apps, archive, approval, &verified)
    }

    const SUB: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-t1/providers/Microsoft.App";
    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    const ENDPOINT: &str = "https://t1-reader.internal.contoso.example";
    const AUDIENCE: &str = "vlite-reader-t1";
    const TOKEN_REF: &str = "reader-admin-token";
    const DB: &str = "/data/reader-a/database.vlite";
    const APPLY: &str = "/run/vlite/reader.json";
    const TRUST: &str = "/run/vlite/trust.json";
    const TARGET: &str = "/run/vlite/archive-target.json";
    const CONTROL_TARGET: &str = "/run/vlite/control-target.json";
    const KEYS: &str = "/run/vlite/public-keys.json";
    /// Planted in rejected inputs; no refusal may repeat it.
    const SENTINEL: &str = "zz-sentinel-9f3c";
    const READER_MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-t1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/t1-reader";
    const READER_CLIENT: &str = "11111111-2222-4333-8444-55555555abcd";
    const WRITER_MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-t1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/t1-writer";
    const WRITER_CLIENT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn reader_identity() -> Identity {
        Identity {
            resource_id: READER_MI.into(),
            client_id: READER_CLIENT.into(),
        }
    }

    fn reader_app() -> String {
        format!("{SUB}/containerApps/t1-reader")
    }

    fn writer_app() -> String {
        format!("{SUB}/containerApps/t1-writer")
    }

    fn env_id() -> String {
        format!("{SUB}/managedEnvironments/t1-env")
    }

    /// The tenant's writer archive as the trusted caller knows it.
    fn archive() -> Archive {
        Archive {
            tenant_id: TENANT.into(),
            account: "t1archive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/t1/".into(),
            writer_identities: vec![Identity {
                resource_id: WRITER_MI.into(),
                client_id: WRITER_CLIENT.into(),
            }],
            control_projection: Some(projection()),
        }
    }

    /// The control-projection location the tenant's record binds:
    /// isolated from the archive's containers.
    fn projection() -> ProjectionTarget {
        ProjectionTarget {
            account: "t1archive".into(),
            container: "control".into(),
            coordination_container: Some("control-coordination".into()),
            prefix: "tenants/t1/".into(),
        }
    }

    fn sha(bytes: &[u8]) -> String {
        sha256_hex(bytes)
    }

    fn image() -> String {
        format!("contoso.azurecr.io/vlite@sha256:{}", "a".repeat(64))
    }

    fn app_body() -> Value {
        let (volumes, mounts) = aca::delivery_for_test(1);
        json!({
            "location": "westeurope",
            "identity": {"type": "UserAssigned", "userAssignedIdentities": {READER_MI: {}}},
            "properties": {
                "environmentId": env_id(),
                "configuration": {
                    "activeRevisionsMode": "Single",
                    "ingress": {"external": false, "targetPort": 8080, "allowInsecure": false}
                },
                "template": {
                    "containers": [{
                        "name": "reader",
                        "image": image(),
                        "args": [
                            DB, "--serve-mode", "reader",
                            "--reader-apply-file", APPLY,
                            "--gateway-trust-file", TRUST,
                            "--bind", "0.0.0.0:8080", "--allow-remote"
                        ],
                        "env": [
                            {"name": "VLITE_AUTH_TOKEN", "secretRef": TOKEN_REF},
                            {"name": "RUST_LOG", "value": "info"}
                        ],
                        "resources": {"cpu": 0.5, "memory": "1Gi"},
                        "volumeMounts": mounts
                    }],
                    "scale": {"minReplicas": 1, "maxReplicas": 2},
                    "volumes": volumes
                }
            }
        })
    }

    fn bundle() -> Value {
        principal_envelope::generate("k1", 1).unwrap().1
    }

    fn files() -> Value {
        json!([
            {"path": APPLY, "kind": "reader_apply", "content": {
                "target_file": TARGET,
                "follower_dir": "/data",
                "capacity_bytes": 1_073_741_824u64,
                "staleness_bound_ms": 30000,
                "poll_interval_ms": 1000,
                "isolated_pins": true
            }},
            {"path": TRUST, "kind": "gateway_trust", "content": {
                "audience": AUDIENCE,
                "public_key_bundle_file": KEYS,
                "control_projection": {
                    "store": {"target_file": CONTROL_TARGET, "object": "control/t1.json"},
                    "tenant": TENANT
                },
                "s_ctl_ms": 30000,
                "poll_interval_ms": 1000,
                "skew_ms": 5000,
                "max_lifetime_ms": 300000,
                "readiness_propagation_ms": 10000
            }},
            {"path": TARGET, "kind": "storage_target", "content": {
                "account": "t1archive",
                "container": "sets",
                "coordination_container": "coordination",
                "prefix": "tenants/t1/",
                "auth": "managed_identity",
                "client_id": READER_CLIENT
            }},
            {"path": KEYS, "kind": "public_key_bundle", "content": bundle()},
            {"path": CONTROL_TARGET, "kind": "storage_target", "content": {
                "account": "t1archive",
                "container": "control",
                "coordination_container": "control-coordination",
                "prefix": "tenants/t1/",
                "auth": "managed_identity",
                "client_id": READER_CLIENT
            }}
        ])
    }

    fn profile() -> Value {
        json!({
            "schema": PROFILE_SCHEMA,
            "tenant_id": TENANT,
            "reader_app_id": reader_app(),
            "environment_id": env_id(),
            "endpoint": ENDPOINT,
            "audience": AUDIENCE,
            "resources": [
                {"id": env_id(), "ownership": "verified", "body": {"location": "westeurope"}},
                {"id": reader_app(), "ownership": "owned", "body": app_body()}
            ],
            "files": files()
        })
    }

    fn scaling() -> Value {
        json!({
            "schema": SCALING_SCHEMA,
            "reader_app_id": reader_app(),
            "min_replicas": 1,
            "max_replicas": 2
        })
    }

    fn fleet(profile: &[u8], scaling: &[u8], min: u32, max: u32, routing: ReadRouting) -> Payload {
        Payload::SetReaders {
            tenant_id: TENANT.into(),
            fleet: Fleet::Present {
                min_replicas: min,
                max_replicas: max,
                reader_profile: sha(profile),
                scaling_rule: sha(scaling),
                read_routing: routing,
            },
        }
    }

    fn loaded_from(payload: Payload, contents: &[&[u8]]) -> Loaded {
        let contents: BTreeMap<String, Vec<u8>> = contents
            .iter()
            .map(|bytes| (sha(bytes), bytes.to_vec()))
            .collect();
        Loaded {
            intent: Intent {
                schema: SCHEMA.into(),
                operation_id: "op-1".into(),
                principal: "admin-1".into(),
                idempotency_key_digest: sha(b"key"),
                request_digest: sha(&serde_json::to_vec(&payload).unwrap()),
                tenant_id: TENANT.into(),
                payload,
                contents: contents.keys().cloned().collect(),
                created_unix_ms: 1,
            },
            contents,
        }
    }

    /// One resolution input set; tests change one part of it.
    struct Case {
        profile: Vec<u8>,
        scaling: Vec<u8>,
        min: u32,
        max: u32,
        routing: ReadRouting,
        writers: Vec<String>,
        archive: Option<Archive>,
    }

    impl Case {
        fn new(profile: &Value, scaling: &Value) -> Self {
            Self {
                profile: serde_json::to_vec(profile).unwrap(),
                scaling: serde_json::to_vec(scaling).unwrap(),
                min: 1,
                max: 2,
                routing: ReadRouting::WriterOnly,
                writers: vec![writer_app()],
                archive: Some(archive()),
            }
        }

        fn loaded(&self) -> Loaded {
            loaded_from(
                fleet(
                    &self.profile,
                    &self.scaling,
                    self.min,
                    self.max,
                    self.routing,
                ),
                &[&self.profile, &self.scaling],
            )
        }

        /// Pinned to this case's exact bytes and, where readable, its
        /// declared bindings, so refusals come from validation. The token
        /// is the layout's startup token secret where the body declares
        /// one (the current template), else `VLITE_AUTH_TOKEN`'s.
        fn approval(&self) -> Approval {
            let doc: Value = serde_json::from_slice(&self.profile).unwrap_or(Value::Null);
            let field = |name: &str| doc[name].as_str().unwrap_or_default().to_owned();
            let token = doc["resources"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["id"] == doc["reader_app_id"])
                .and_then(|r| aca::reader_delivery(&r["body"]).ok().flatten())
                .and_then(|d| d.token)
                .unwrap_or_else(|| TOKEN_REF.into());
            Approval {
                reader_profile: sha(&self.profile),
                scaling_rule: sha(&self.scaling),
                tenant_id: TENANT.into(),
                reader_app_id: field("reader_app_id"),
                environment_id: field("environment_id"),
                endpoint: field("endpoint"),
                audience: field("audience"),
                token_secret_ref: token,
                key_secret_ref: None,
                delivery: approved_delivery_for_test(&doc),
                identity: reader_identity(),
            }
        }

        fn run(&self) -> Result<Resolved, ApiError> {
            resolve(
                &self.loaded(),
                &self.writers,
                self.archive.as_ref(),
                Some(&self.approval()),
            )
        }

        fn run_dd009(&self) -> Result<Resolved, ApiError> {
            resolve_dd009(
                &self.loaded(),
                &self.writers,
                self.archive.as_ref(),
                Some(&self.approval()),
            )
        }
    }

    fn base() -> Case {
        Case::new(&profile(), &scaling())
    }

    #[test]
    fn strict_profile_omission_is_not_a_legacy_downgrade() {
        let legacy = base();
        assert!(
            legacy.run().is_ok(),
            "ordinary legacy profiles must remain valid"
        );
        let result = resolve_dd009(
            &legacy.loaded(),
            &legacy.writers,
            legacy.archive.as_ref(),
            Some(&legacy.approval()),
        );
        assert!(
            result.is_err(),
            "DD-009 profile omission resolved as legacy before adapter/claim"
        );
        refused(result, "reader_enrollment_required");

        for value in [Value::Null, json!(false), json!("legacy"), json!({})] {
            let mut doc = profile();
            doc["files"][0]["content"]["enrollment_target"] = value.clone();
            let code = if value.is_null() {
                "reader_enrollment_required"
            } else {
                "reader_profile_invalid"
            };
            refused(Case::new(&doc, &scaling()).run_dd009(), code);
        }

        let strict = strict_profile();
        let approved = Case::new(&strict, &scaling());
        refused(approved.run_dd009(), "reader_enrollment_unproven");
        refused(approved.run(), "reader_profile_invalid");
        let original_approval = approved.approval();
        for edit in [
            |doc: &mut Value| {
                doc["files"][0]["content"]
                    .as_object_mut()
                    .unwrap()
                    .remove("enrollment_target");
            },
            |doc: &mut Value| {
                doc["files"][0]["content"]["enrollment_target"]["receipt_sha256"] =
                    json!("3".repeat(64));
            },
            |doc: &mut Value| {
                doc["files"][0]["content"]["enrollment_target"]["selected_head"]["sequence"] =
                    json!(5);
            },
        ] {
            let mut tampered = strict.clone();
            edit(&mut tampered);
            let changed = Case::new(&tampered, &scaling());
            assert_ne!(
                original_approval.reader_profile,
                changed.approval().reader_profile
            );
            assert_ne!(original_approval.delivery, changed.approval().delivery);
            refused(
                resolve_dd009(
                    &changed.loaded(),
                    &changed.writers,
                    changed.archive.as_ref(),
                    Some(&original_approval),
                ),
                "reader_profile_unapproved",
            );
            let mut corrupt = approved.loaded();
            corrupt.contents.insert(
                original_approval.reader_profile.clone(),
                changed.profile.clone(),
            );
            refused(
                resolve_dd009(
                    &corrupt,
                    &approved.writers,
                    approved.archive.as_ref(),
                    Some(&original_approval),
                ),
                "operation_input_unavailable",
            );
        }

        let mut encrypted = strict;
        encrypted["resources"][1]["body"]["properties"]["template"]["containers"][0]["args"]
            .as_array_mut()
            .unwrap()
            .extend([json!("--encryption-key-file"), json!("/run/vlite/key")]);
        refused(
            Case::new(&encrypted, &scaling()).run_dd009(),
            "reader_role_unsafe",
        );
    }

    fn strict_profile() -> Value {
        let mut doc = profile();
        let target_bytes = serde_json::to_vec(&doc["files"][2]["content"]).unwrap();
        let set_id = cloud_backup::new_set_id(1_000).unwrap();
        let manifest = "a".repeat(64);
        let target = json!({
            "schema": EnrollmentTarget::SCHEMA,
            "archive_target_sha256": sha(&target_bytes),
            "authority_prefix": "tenants/t1/",
            "installation_id": "installation-t1",
            "scope_id": "scope-t1",
            "lineage": "b".repeat(16),
            "epoch": 2,
            "writer_id": "c".repeat(32),
            "claim_revision": "d".repeat(32),
            "startup_attempt_nonce": "e".repeat(32),
            "receipt_sha256": "f".repeat(64),
            "receipt_etag": "\"claim-etag\"",
            "first_head_sha256": "3".repeat(64),
            "first_head_etag": "\"first-head-etag\"",
            "source_revision": "1".repeat(32),
            "source_etag": "\"receipt-etag\"",
            "baseline_set_id": set_id,
            "baseline_manifest_sha256": manifest,
            "selected_head": {
                "epoch": 2,
                "set_id": set_id,
                "manifest_sha256": manifest,
                "index_sha256": null,
                "sequence": 4,
                "chain_sha256": "2".repeat(64)
            },
            "memory_binding_generation": 0
        });
        serde_json::from_value::<EnrollmentTarget>(target.clone()).unwrap();
        doc["files"][0]["content"]["enrollment_target"] = target;
        doc
    }

    #[test]
    fn dd009_target_uses_core_schema_and_stays_closed_without_trusted_dispatch() {
        let original = strict_profile();
        for (field, value) in [
            ("schema", json!("vlite.reader-enrollment/0")),
            ("archive_target_sha256", json!("0".repeat(64))),
            ("authority_prefix", json!("another/tenant/")),
            ("unexpected", json!(SENTINEL)),
            ("epoch", json!("not-an-epoch")),
        ] {
            let mut doc = original.clone();
            doc["files"][0]["content"]["enrollment_target"][field] = value;
            refused(
                Case::new(&doc, &scaling()).run_dd009(),
                "reader_profile_invalid",
            );
        }
        let keys: Vec<String> = original["files"][0]["content"]["enrollment_target"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        for key in keys {
            let mut doc = original.clone();
            doc["files"][0]["content"]["enrollment_target"]
                .as_object_mut()
                .unwrap()
                .remove(&key);
            assert!(Case::new(&doc, &scaling()).run_dd009().is_err(), "{key}");
        }
        let mut doc = original;
        doc["files"][0]["content"]["enrollment_target"]["selected_head"]["unexpected"] =
            json!(SENTINEL);
        refused(
            Case::new(&doc, &scaling()).run_dd009(),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn dd009_linkage_validation_is_not_receipt_authentication() {
        for (field, invalid, forged) in [
            ("claim_revision", json!("bad"), json!("2".repeat(32))),
            ("startup_attempt_nonce", json!("bad"), json!("3".repeat(32))),
            ("receipt_sha256", json!("bad"), json!("4".repeat(64))),
            ("receipt_etag", json!(""), json!("\"forged-etag\"")),
            ("first_head_sha256", json!("bad"), json!("5".repeat(64))),
            (
                "first_head_etag",
                json!("control\n"),
                json!("\"forged-etag\""),
            ),
            ("memory_binding_generation", json!(1_u64 << 53), json!(42)),
        ] {
            let mut doc = strict_profile();
            doc["files"][0]["content"]["enrollment_target"][field] = invalid;
            refused(
                Case::new(&doc, &scaling()).run_dd009(),
                "reader_profile_invalid",
            );
            doc["files"][0]["content"]["enrollment_target"][field] = forged;
            let target: EnrollmentTarget =
                serde_json::from_value(doc["files"][0]["content"]["enrollment_target"].clone())
                    .unwrap();
            target
                .validate_bytes(&serde_json::to_vec(&doc["files"][2]["content"]).unwrap())
                .unwrap();
            refused(
                Case::new(&doc, &scaling()).run_dd009(),
                "reader_enrollment_unproven",
            );
        }
    }

    #[test]
    fn dd009_generation_cannot_emit_a_legacy_profile_or_unvalidated_target() {
        let spec = spec(1);
        assert_eq!(
            require_enrollment(None).unwrap_err().code,
            "reader_enrollment_required"
        );
        let (_env, _, verified) = authenticated();
        assert_eq!(
            generate_dd009(&spec, &verified).unwrap_err().code,
            "reader_enrollment_unproven"
        );
        assert!(
            generate(&spec).is_ok(),
            "legacy generation must remain valid"
        );
    }

    fn authenticated() -> (
        crate::server::cloud_recovery::tests::Env,
        Spec,
        crate::server::reader_apply::enrollment::VerifiedEnrollment,
    ) {
        use crate::server::reader_apply::enrollment::{self, Expect};
        let (env, _, _) = enrollment::tests::setup_strict_ha();
        let mut spec = spec(1);
        spec.archive.account = "archive".into();
        spec.archive.container = "data".into();
        spec.archive.prefix = "vlite/prod/".into();
        let generated = generate(&spec).unwrap();
        let doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        let bytes = serde_json::to_vec(&doc["files"][2]["content"]).unwrap();
        enrollment::tests::publish(&env, &bytes);
        let verified =
            enrollment::verify(&env.sets, &spec.archive.prefix, &bytes, Expect::default()).unwrap();
        (env, spec, verified)
    }

    #[test]
    fn managed_dispatch_cannot_downgrade_an_encrypted_writer_to_keyless_readers() {
        let (env, spec, verified) = authenticated();
        let generated = generate_dd009(&spec, &verified).unwrap();
        let case = generated_case(&generated);
        let stored = archive_target::Reader {
            deployment_id: "t1".into(),
            encrypted: true,
            create_operation: "c".repeat(32),
            create_request_digest: "d".repeat(64),
            target_generation: 1,
            archive: spec.archive,
            writer_apps: case.writers.clone(),
            approval: Some(case.approval()),
        };
        let result = dispatch(
            ReaderClass::Managed,
            &case.loaded(),
            &stored,
            Some(&env.sets),
            Some(verified.target().memory_binding_generation),
        );
        assert_eq!(result.err().unwrap().code, "reader_input_binding_mismatch");
    }

    #[test]
    fn managed_encrypted_reader_requires_its_operation_and_deployment_even_with_valid_receipts() {
        let (env, mut spec, verified) = authenticated();
        let op = "a".repeat(32);
        let name = aca::bound_app_name(&op, "reader").unwrap();
        spec.reader_app_id = format!("{SUB}/containerApps/{name}");
        spec.encrypted_operation = Some(op.clone());
        spec.control_object = seed::custody::runtime::CONTROL_OBJECT.into();
        spec.token_secret_ref = "backend-token-g1".into();
        spec.projection_deployment_id = Some("tenant-a".into());
        let pair = generate_dd009(&spec, &verified).unwrap();
        let case = generated_case(&pair);
        let mut loaded = case.loaded();
        loaded.intent.operation_id.clone_from(&op);
        let mut approval = case.approval();
        approval.key_secret_ref = Some(key_reference(&op, TENANT, &spec.reader_app_id).unwrap());
        let mut stored = archive_target::Reader {
            deployment_id: "tenant-a".into(),
            encrypted: true,
            create_operation: "c".repeat(32),
            create_request_digest: "d".repeat(64),
            target_generation: 1,
            archive: spec.archive,
            writer_apps: case.writers.clone(),
            approval: Some(approval),
        };
        let run = |loaded: &Loaded, stored: &archive_target::Reader| {
            dispatch(
                ReaderClass::Managed,
                loaded,
                stored,
                Some(&env.sets),
                Some(verified.target().memory_binding_generation),
            )
        };
        let (resolved, witness) = run(&loaded, &stored).unwrap();
        assert_eq!(resolved.reader_create_operation, Some(op));
        let witness = witness.unwrap();
        assert_eq!(witness.target(), verified.target());
        let evidence = CredentialEnrollment {
            port: &env.sets,
            verified: &witness,
        };
        let stage = |generation, proof| {
            resolve_credentials(ReaderClass::Managed, &loaded, &stored, generation, proof)
        };
        let generation = witness.target().memory_binding_generation;
        assert_eq!(
            stage(Some(generation), Some(evidence)).unwrap().secrets,
            resolved.secrets
        );
        assert!(stage(None, Some(evidence)).is_err());
        assert!(stage(Some(generation + 1), Some(evidence)).is_err());
        assert!(stage(Some(generation), None).is_err());
        let authority = format!("{}authority.json", stored.archive.prefix);
        env.meta
            .set_raw(&authority, &env.meta.raw(&authority).unwrap());
        assert_eq!(
            stage(Some(generation), Some(evidence)).err().unwrap().code,
            "reader_enrollment_stale"
        );
        loaded.intent.operation_id = "b".repeat(32);
        assert!(run(&loaded, &stored).is_err());
        loaded.intent.operation_id = "a".repeat(32);
        stored.deployment_id = "tenant-b".into();
        assert_eq!(
            run(&loaded, &stored).err().unwrap().code,
            "reader_input_binding_mismatch"
        );
    }

    #[test]
    fn dd009_verified_enrollment_lifts_generation_and_resolution_for_the_derived_target_only() {
        let (env, spec, verified) = authenticated();
        let generated = generate_dd009(&spec, &verified).unwrap();
        let mut case = generated_case(&generated);
        case.archive = Some(spec.archive.clone());
        let run = |case: &Case| {
            super::resolve_dd009(
                &case.loaded(),
                &case.writers,
                case.archive.as_ref(),
                Some(&case.approval()),
                &verified,
            )
        };
        assert!(run(&case).is_ok());
        let original: Value = serde_json::from_slice(&generated.profile).unwrap();
        for (field, forged) in [
            ("claim_revision", json!("2".repeat(32))),
            ("startup_attempt_nonce", json!("3".repeat(32))),
            ("receipt_etag", json!("\"forged\"")),
            ("source_revision", json!("4".repeat(32))),
            ("source_etag", json!("\"forged\"")),
            ("memory_binding_generation", json!(42)),
        ] {
            let mut doc = original.clone();
            doc["files"][0]["content"]["enrollment_target"][field] = forged;
            let mut changed = Case::new(&doc, &serde_json::from_slice(&generated.scaling).unwrap());
            changed.archive = Some(spec.archive.clone());
            refused(run(&changed), "reader_enrollment_unproven");
        }
        for edit in [
            (|archive: &mut Archive| archive.account = "foreign".into()) as fn(&mut Archive),
            |archive| archive.container = "foreign".into(),
            |archive| archive.coordination_container = Some("foreign".into()),
            |archive| archive.prefix = "foreign/".into(),
        ] {
            let mut other = spec.clone();
            edit(&mut other.archive);
            assert_eq!(
                generate_dd009(&other, &verified).unwrap_err().code,
                "reader_enrollment_unproven"
            );
        }
        let mut other = spec.clone();
        other.identity.client_id = "22222222-2222-4333-8444-55555555abcd".into();
        assert_eq!(
            generate_dd009(&other, &verified).unwrap_err().code,
            "reader_enrollment_unproven"
        );
        let mut bytes = retained_archive_target(&generated.profile).unwrap();
        bytes.push(b' ');
        env.meta.remove(&verified.binding().claim.name);
        env.meta.remove(&verified.binding().first_head.name);
        enrollment::tests::publish(&env, &bytes);
        let noncanonical =
            enrollment::verify(&env.sets, &spec.archive.prefix, &bytes, Expect::default()).unwrap();
        assert_eq!(
            generate_dd009(&spec, &noncanonical).unwrap_err().code,
            "reader_enrollment_unproven"
        );
    }

    #[test]
    fn dd009_strict_resolution_still_runs_every_later_file_check() {
        let (_env, spec, verified) = authenticated();
        let generated = generate_dd009(&spec, &verified).unwrap();
        let original: Value = serde_json::from_slice(&generated.profile).unwrap();
        let scaling = serde_json::from_slice(&generated.scaling).unwrap();
        for (edit, code) in [
            (
                (|doc: &mut Value| doc["files"][1]["content"]["control_state"] = json!({}))
                    as fn(&mut Value),
                "reader_role_unsafe",
            ),
            (
                |doc| doc["files"][1]["content"]["audience"] = json!("foreign"),
                "reader_input_binding_mismatch",
            ),
            (
                |doc| doc["files"][3]["content"] = json!({}),
                "reader_profile_invalid",
            ),
            (
                |doc| doc["files"][4]["content"]["prefix"] = json!("foreign/"),
                "reader_projection_mismatch",
            ),
            (
                |doc| {
                    doc["files"].as_array_mut().unwrap().push(json!({
                        "path":"/run/unused.json", "kind":"storage_target", "content":{}
                    }));
                },
                "reader_file_unresolved",
            ),
            (
                |doc| doc["files"][1]["path"] = json!("/elsewhere/trust.json"),
                "reader_file_unresolved",
            ),
            (
                |doc| {
                    doc["files"][1]["path"] = json!("/elsewhere/trust.json");
                    for arg in
                        generated_body(doc)["properties"]["template"]["containers"][0]["args"]
                            .as_array_mut()
                            .unwrap()
                    {
                        if arg.as_str() == Some(TRUST) {
                            *arg = json!("/elsewhere/trust.json");
                        }
                    }
                },
                "reader_file_undelivered",
            ),
        ] {
            let mut doc = original.clone();
            edit(&mut doc);
            let mut case = Case::new(&doc, &scaling);
            case.archive = Some(spec.archive.clone());
            refused(
                super::resolve_dd009(
                    &case.loaded(),
                    &case.writers,
                    case.archive.as_ref(),
                    Some(&case.approval()),
                    &verified,
                ),
                code,
            );
        }
    }

    fn with(edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        let mut doc = profile();
        edit(&mut doc);
        Case::new(&doc, &scaling()).run()
    }

    fn with_body(edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        with(|doc| edit(&mut doc["resources"][1]["body"]))
    }

    fn with_container(edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        with_body(|body| edit(&mut body["properties"]["template"]["containers"][0]))
    }

    fn with_file(index: usize, edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        with(|doc| edit(&mut doc["files"][index]["content"]))
    }

    #[track_caller]
    fn refused(result: Result<Resolved, ApiError>, code: &str) -> ApiError {
        match result {
            Ok(_) => panic!("expected {code}, resolved"),
            Err(error) => {
                assert_eq!(error.code, code, "{}", error.message);
                assert!(!error.message.contains(SENTINEL), "{}", error.message);
                error
            }
        }
    }

    #[test]
    fn a_complete_approved_pair_resolves_to_data_only() {
        let case = base();
        let resolved = case.run().unwrap();
        assert_eq!(resolved.tenant_id, TENANT);
        assert_eq!(resolved.reader_profile, sha(&case.profile));
        assert_eq!(resolved.scaling_rule, sha(&case.scaling));
        assert_eq!(resolved.reader.resource, reader_app());
        assert_eq!(resolved.reader.ownership, aca::Ownership::Owned);
        assert!(resolved.reader.app);
        assert_eq!(resolved.environment_id, env_id());
        assert_eq!(resolved.endpoint, ENDPOINT);
        assert_eq!(resolved.audience, AUDIENCE);
        assert_eq!((resolved.min_replicas, resolved.max_replicas), (1, 2));
        assert_eq!(resolved.token_secret_ref, TOKEN_REF);
        assert_eq!(resolved.profile.reader().unwrap(), &resolved.reader);
        let paths: Vec<(&str, FileKind)> = resolved
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.kind))
            .collect();
        assert_eq!(
            paths,
            [
                (TARGET, FileKind::StorageTarget),
                (CONTROL_TARGET, FileKind::StorageTarget),
                (KEYS, FileKind::PublicKeyBundle),
                (APPLY, FileKind::ReaderApply),
                (TRUST, FileKind::GatewayTrust),
            ]
        );
        assert_eq!(resolved.delivery.generation, 1);
        assert_eq!(resolved.delivery.projections.len(), 5);
        let retained: Value = serde_json::from_slice(&case.profile).unwrap();
        for file in &resolved.files {
            let content = retained["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["path"] == file.path.as_str())
                .unwrap()["content"]
                .clone();
            assert_eq!(file.bytes, serde_json::to_vec(&content).unwrap());
        }
        // Resolution is pure: the intent is untouched and still writer-only.
        let loaded = case.loaded();
        resolve(
            &loaded,
            &case.writers,
            Some(&archive()),
            Some(&case.approval()),
        )
        .unwrap();
        assert_eq!(loaded.intent, case.loaded().intent);
    }

    #[test]
    fn a_missing_approval_is_an_explicit_refusal() {
        let case = base();
        let error = refused(
            resolve(&case.loaded(), &case.writers, Some(&archive()), None),
            "reader_approval_unavailable",
        );
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    }

    /// The trusted record holds no retained content, so it is checked
    /// before the approval: a production caller with only the store-bound
    /// archive consumes it, and an absent, foreign, unanchored or
    /// projection-free record is never masked by the missing approval.
    /// Unapproved retained content is still not interpreted.
    #[test]
    fn the_store_record_is_checked_before_the_missing_approval() {
        let case = base();
        let without = |archive: Option<&Archive>| resolve(&case.loaded(), &[], archive, None);
        refused(without(None), "reader_archive_unavailable");
        let foreign = Archive {
            tenant_id: "fedcba9876543210fedcba9876543210".into(),
            ..archive()
        };
        refused(without(Some(&foreign)), "reader_archive_mismatch");
        let unanchored = Archive {
            writer_identities: Vec::new(),
            ..archive()
        };
        refused(without(Some(&unanchored)), "reader_identity_unanchored");
        let unbound = Archive {
            control_projection: None,
            ..archive()
        };
        refused(without(Some(&unbound)), "reader_projection_unbound");
        refused(without(Some(&archive())), "reader_approval_unavailable");
        let garbage = Case {
            profile: b"not a reader profile".to_vec(),
            ..base()
        };
        refused(
            resolve(&garbage.loaded(), &[], Some(&archive()), None),
            "reader_approval_unavailable",
        );
    }

    #[test]
    fn the_approval_pins_both_digests_and_every_binding() {
        let case = base();
        let edits: [fn(&mut Approval); 8] = [
            |a| a.reader_profile = sha(b"other"),
            |a| a.scaling_rule = sha(b"other"),
            |a| a.tenant_id = "fedcba9876543210fedcba9876543210".into(),
            |a| a.reader_app_id = format!("{SUB}/containerApps/t1-reader-2"),
            |a| a.environment_id = format!("{SUB}/managedEnvironments/t1-env-2"),
            |a| a.endpoint = "https://t1-reader-2.internal.contoso.example".into(),
            |a| a.audience = "vlite-reader-t2".into(),
            |a| a.token_secret_ref = "writer-admin-token".into(),
        ];
        for edit in edits {
            let mut approval = case.approval();
            edit(&mut approval);
            let error = refused(
                resolve(
                    &case.loaded(),
                    &case.writers,
                    Some(&archive()),
                    Some(&approval),
                ),
                "reader_profile_unapproved",
            );
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        // Case differences are not approval either.
        let mut approval = case.approval();
        approval.reader_app_id = reader_app().to_ascii_uppercase();
        refused(
            resolve(
                &case.loaded(),
                &case.writers,
                Some(&archive()),
                Some(&approval),
            ),
            "reader_profile_unapproved",
        );
    }

    #[test]
    fn retained_content_must_be_present_and_match_its_digest() {
        let case = base();
        let mut loaded = case.loaded();
        loaded.contents.remove(&sha(&case.scaling));
        let error = refused(
            resolve(
                &loaded,
                &case.writers,
                Some(&archive()),
                Some(&case.approval()),
            ),
            "operation_input_unavailable",
        );
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        let mut loaded = case.loaded();
        loaded.contents.insert(sha(&case.profile), b"{}".to_vec());
        refused(
            resolve(
                &loaded,
                &case.writers,
                Some(&archive()),
                Some(&case.approval()),
            ),
            "operation_input_unavailable",
        );
    }

    #[test]
    fn only_a_present_writer_only_reader_fleet_has_inputs() {
        let mut case = base();
        case.routing = ReadRouting::Readers;
        refused(case.run(), "reader_routing_unqualified");
        let absent = loaded_from(
            Payload::SetReaders {
                tenant_id: TENANT.into(),
                fleet: Fleet::Absent {},
            },
            &[],
        );
        refused(
            resolve(
                &absent,
                &[writer_app()],
                Some(&archive()),
                Some(&base().approval()),
            ),
            "profile_unsupported",
        );
        let retire = loaded_from(
            Payload::Retire {
                tenant_id: TENANT.into(),
                expected_receipt: "0".repeat(64),
                reason: "r".into(),
                data_disposition: DataDisposition::Retain,
            },
            &[],
        );
        refused(
            resolve(
                &retire,
                &[writer_app()],
                Some(&archive()),
                Some(&base().approval()),
            ),
            "profile_unsupported",
        );
    }

    #[test]
    fn unsupported_versions_and_unknown_or_duplicate_fields_are_refused() {
        refused(
            with(|d| d["schema"] = json!("vlite.reader-profile/2")),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["extra"] = json!(SENTINEL)),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["files"][0]["extra"] = json!(SENTINEL)),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["files"][0]["content"]["extra"] = json!(SENTINEL)),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["files"][1]["content"]["extra"] = json!(SENTINEL)),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["files"][2]["content"]["extra"] = json!(SENTINEL)),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["files"][0]["kind"] = json!("writer_profile")),
            "reader_profile_invalid",
        );
        let mut doc = profile();
        doc.as_object_mut().unwrap().remove("endpoint");
        refused(Case::new(&doc, &scaling()).run(), "reader_profile_invalid");
        let mut bad = scaling();
        bad["schema"] = json!("vlite.reader-scaling/2");
        refused(Case::new(&profile(), &bad).run(), "reader_scaling_invalid");
        let mut bad = scaling();
        bad["rules"] = json!([]);
        refused(Case::new(&profile(), &bad).run(), "reader_scaling_invalid");
        // Duplicate keys, which a lenient parser would silently collapse.
        let text = String::from_utf8(serde_json::to_vec(&profile()).unwrap()).unwrap();
        let mut dup = base();
        dup.profile = text
            .replacen(
                '{',
                &format!("{{\"endpoint\":\"https://{SENTINEL}.example\","),
                1,
            )
            .into_bytes();
        refused(dup.run(), "reader_profile_invalid");
        let mut dup = base();
        dup.scaling = br#"{"schema":"vlite.reader-scaling/1","reader_app_id":"x","min_replicas":1,"max_replicas":2,"max_replicas":9}"#.to_vec();
        refused(dup.run(), "reader_scaling_invalid");
        let mut not_json = base();
        not_json.profile = SENTINEL.as_bytes().to_vec();
        refused(not_json.run(), "reader_profile_invalid");
    }

    #[test]
    fn oversized_inputs_are_refused() {
        let mut big = base();
        let mut doc = profile();
        doc["audience"] = json!("a".repeat(MAX_PROFILE_BYTES));
        big.profile = serde_json::to_vec(&doc).unwrap();
        let error = refused(big.run(), "reader_profile_invalid");
        assert!(error.message.contains("too large"), "{}", error.message);
        let mut big = base();
        let mut doc = scaling();
        doc["reader_app_id"] = json!("a".repeat(MAX_SCALING_BYTES));
        big.scaling = serde_json::to_vec(&doc).unwrap();
        let error = refused(big.run(), "reader_scaling_invalid");
        assert!(error.message.contains("too large"), "{}", error.message);
        let error = refused(
            with_file(3, |c| c["padding"] = json!("p".repeat(MAX_FILE_BYTES))),
            "reader_profile_invalid",
        );
        assert!(error.message.contains("too large"), "{}", error.message);
        refused(
            with(|d| {
                let file = d["files"][0].clone();
                let files = d["files"].as_array_mut().unwrap();
                for i in 0..MAX_FILES {
                    let mut extra = file.clone();
                    extra["path"] = json!(format!("/etc/vlite/extra-{i}.json"));
                    files.push(extra);
                }
            }),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn tenant_app_and_environment_must_bind_exactly() {
        refused(
            with(|d| d["tenant_id"] = json!("fedcba9876543210fedcba9876543210")),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| d["reader_app_id"] = json!(format!("{SUB}/containerApps/t1-reader-2"))),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| {
                d["reader_app_id"] = json!(reader_app().replace("containerApps", "CONTAINERAPPS"))
            }),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| d["environment_id"] = json!(format!("{SUB}/managedEnvironments/t1-env-2"))),
            "reader_input_binding_mismatch",
        );
        refused(
            with_body(|b| {
                b["properties"]["environmentId"] =
                    json!(format!("{SUB}/managedEnvironments/t1-env-2"))
            }),
            "reader_input_binding_mismatch",
        );
        let mut other = scaling();
        other["reader_app_id"] = json!(format!("{SUB}/containerApps/t1-reader-2"));
        refused(
            Case::new(&profile(), &other).run(),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| {
                d["files"][1]["content"]["control_projection"]["tenant"] =
                    json!("fedcba9876543210fedcba9876543210")
            }),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| d["files"][1]["content"]["audience"] = json!("vlite-reader-t2")),
            "reader_input_binding_mismatch",
        );
        // Only the reader app and its environment are named.
        refused(
            with(|d| {
                d["resources"].as_array_mut().unwrap().push(json!({
                    "id": writer_app(), "ownership": "verified", "body": {"location": "westeurope"}
                }));
            }),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["environment_id"] = json!(reader_app())),
            "reader_profile_invalid",
        );
    }

    /// `New-VLiteHaReaderTemplate` (`deploy/azure-container-apps/ha/
    /// templates.ps1`) names the environment `managedEnvironmentId`; the
    /// Rust profiles name it `environmentId`. Either one spelling, exactly
    /// once, binds; both, a case twin, or a wrong value is refused.
    #[test]
    fn the_environment_is_named_once_in_either_existing_spelling() {
        fn rename(b: &mut Value, to: &str) {
            let props = b["properties"].as_object_mut().unwrap();
            let id = props.remove("environmentId").unwrap();
            props.insert(to.into(), id);
        }
        let resolved = with_body(|b| rename(b, "managedEnvironmentId")).unwrap();
        assert_eq!(resolved.delivery.generation, 1);
        // The generated reader layout and environment spelling together.
        let resolved = with_body(|b| {
            rename(b, "managedEnvironmentId");
            b["properties"]["template"]["volumes"] =
                serde_json::from_str(aca::GENERATED_READER_VOLUMES).unwrap();
            b["properties"]["template"]["containers"][0]["volumeMounts"] =
                serde_json::from_str(aca::GENERATED_READER_MOUNTS).unwrap();
        })
        .unwrap();
        assert_eq!(resolved.delivery.generation, 7);
        let other = json!(format!("{SUB}/managedEnvironments/t1-env-2"));
        type Edit<'a> = Box<dyn Fn(&mut Value) + 'a>;
        let cases: Vec<(Edit, &str)> = vec![
            // Both spellings, equal or not.
            (
                Box::new(|b| b["properties"]["managedEnvironmentId"] = json!(env_id())),
                "reader_input_binding_mismatch",
            ),
            (
                Box::new(|b| b["properties"]["managedEnvironmentId"] = other.clone()),
                "reader_input_binding_mismatch",
            ),
            // The template spelling with the wrong environment.
            (
                Box::new(|b| {
                    rename(b, "managedEnvironmentId");
                    b["properties"]["managedEnvironmentId"] = other.clone();
                }),
                "reader_input_binding_mismatch",
            ),
            // Case twins ARM may treat as the same member (the existing
            // spelling rule of `get`).
            (
                Box::new(|b| rename(b, "EnvironmentId")),
                "reader_profile_invalid",
            ),
            (
                Box::new(|b| rename(b, "managedenvironmentid")),
                "reader_profile_invalid",
            ),
            (
                Box::new(|b| {
                    rename(b, "managedEnvironmentId");
                    b["properties"]["ManagedEnvironmentId"] = json!(env_id());
                }),
                "reader_profile_invalid",
            ),
            // Neither, or not a string.
            (
                Box::new(|b| {
                    b["properties"]
                        .as_object_mut()
                        .unwrap()
                        .remove("environmentId");
                }),
                "reader_input_binding_mismatch",
            ),
            (
                Box::new(|b| b["properties"]["environmentId"] = json!(null)),
                "reader_input_binding_mismatch",
            ),
        ];
        for (edit, code) in cases {
            refused(with_body(|b| edit(b)), code);
        }
    }

    #[test]
    fn only_an_explicit_canonical_https_origin_is_an_endpoint() {
        let good = [
            "https://reader.contoso.example",
            "https://t1-reader.internal.contoso.example:8443",
        ];
        for endpoint in good {
            with(|d| d["endpoint"] = json!(endpoint)).unwrap();
        }
        let bad = [
            "",
            "http://t1-reader.internal.contoso.example",
            "https://t1-reader.internal.contoso.example/",
            "https://t1-reader.internal.contoso.example/path",
            "https://t1-reader.internal.contoso.example?x=1",
            "https://t1-reader.internal.contoso.example#f",
            "https://user@t1-reader.internal.contoso.example",
            "https://*.internal.contoso.example",
            "https://T1-reader.internal.contoso.example",
            "https://t1-reader.internal.contoso.example:443",
            "https://t1-reader.internal.contoso.example:08443",
            "https://t1-reader.internal.contoso.example:70000",
            "https://t1-reader.internal.contoso.example:",
            "https://10.0.0.4",
            "https://[fd00::1]",
            "https://localhost",
            "https://-bad.contoso.example",
            "https://t1-reader..contoso.example",
            " https://t1-reader.internal.contoso.example",
            "https://zz-sentinel-9f3c.example/\u{7}",
        ];
        for endpoint in bad {
            refused(
                with(|d| d["endpoint"] = json!(endpoint)),
                "reader_endpoint_invalid",
            );
        }
        // Generated platform hostnames are never an explicit endpoint.
        for endpoint in [
            "https://t1-reader.internal.happy-sky-1.westeurope.azurecontainerapps.io",
            "https://azurecontainerapps.io",
        ] {
            let error = refused(
                with(|d| d["endpoint"] = json!(endpoint)),
                "reader_endpoint_invalid",
            );
            assert!(error.message.contains("generated"), "{}", error.message);
        }
        // External or insecure ingress is not a private endpoint.
        refused(
            with_body(|b| b["properties"]["configuration"]["ingress"]["external"] = json!(true)),
            "reader_endpoint_invalid",
        );
        refused(
            with_body(|b| {
                b["properties"]["configuration"]
                    .as_object_mut()
                    .unwrap()
                    .remove("ingress");
            }),
            "reader_endpoint_invalid",
        );
        refused(
            with_body(|b| {
                b["properties"]["configuration"]["ingress"]["allowInsecure"] = json!(true)
            }),
            "reader_endpoint_invalid",
        );
        refused(
            with_body(|b| b["properties"]["configuration"]["ingress"]["targetPort"] = json!(9090)),
            "reader_endpoint_invalid",
        );
        refused(
            with(|d| d["audience"] = json!("bad\u{1}audience")),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn endpoint_substitution_changes_the_digest_not_the_operation_schema() {
        let first = base();
        let mut doc = profile();
        doc["endpoint"] = json!("https://t1-reader-b.internal.contoso.example");
        let second = Case::new(&doc, &scaling());
        assert_ne!(sha(&first.profile), sha(&second.profile));
        let (a, b) = (first.run().unwrap(), second.run().unwrap());
        assert_ne!(a.reader_profile, b.reader_profile);
        assert_ne!(a.endpoint, b.endpoint);
        // The payload carries only digests: no endpoint field, same shape.
        let shape = |case: &Case| {
            let value = serde_json::to_value(&case.loaded().intent.payload).unwrap();
            let fleet: Vec<String> = value["fleet"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            let top: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            (top, fleet)
        };
        assert_eq!(shape(&first), shape(&second));
        let (top, fleet) = shape(&first);
        assert_eq!(top, ["fleet", "kind", "tenant_id"]);
        assert_eq!(
            fleet,
            [
                "max_replicas",
                "min_replicas",
                "read_routing",
                "reader_profile",
                "scaling_rule",
                "state"
            ]
        );
        // A previously serialized intent payload still reads and writes back
        // byte for byte.
        let legacy = format!(
            r#"{{"kind":"set_readers","tenant_id":"{TENANT}","fleet":{{"state":"present","min_replicas":1,"max_replicas":2,"reader_profile":"{}","scaling_rule":"{}","read_routing":"writer_only"}}}}"#,
            "1".repeat(64),
            "2".repeat(64)
        );
        let payload: Payload = serde_json::from_str(&legacy).unwrap();
        assert_eq!(serde_json::to_string(&payload).unwrap(), legacy);
    }

    #[test]
    fn a_writer_alias_in_any_letter_case_or_a_singleton_is_refused() {
        let mut case = base();
        case.writers = vec![reader_app().to_ascii_uppercase()];
        refused(case.run(), "reader_app_mismatch");
        let mut case = base();
        case.writers = vec![writer_app(), reader_app()];
        refused(case.run(), "reader_app_mismatch");
        let mut case = base();
        case.writers = Vec::new();
        refused(case.run(), "reader_anchor_unavailable");
        let singleton = format!("{SUB}/containerApps/vlite-app");
        let mut doc = profile();
        doc["reader_app_id"] = json!(singleton);
        doc["resources"][1]["id"] = json!(singleton);
        let mut scale = scaling();
        scale["reader_app_id"] = json!(singleton);
        refused(Case::new(&doc, &scale).run(), "reader_profile_invalid");
    }

    #[test]
    fn manual_scaling_must_match_the_intent_the_rule_and_the_body() {
        let mut case = base();
        case.max = 3;
        refused(case.run(), "reader_input_binding_mismatch");
        let mut case = base();
        case.min = 0;
        refused(case.run(), "reader_input_binding_mismatch");
        let mut rule = scaling();
        rule["max_replicas"] = json!(3);
        let mut case = Case::new(&profile(), &rule);
        case.max = 3;
        refused(case.run(), "reader_input_binding_mismatch");
        refused(
            with_body(|b| b["properties"]["template"]["scale"]["maxReplicas"] = json!(3)),
            "reader_input_binding_mismatch",
        );
        refused(
            with_body(|b| {
                b["properties"]["template"]["scale"]
                    .as_object_mut()
                    .unwrap()
                    .remove("minReplicas");
            }),
            "reader_input_binding_mismatch",
        );
        refused(
            with_body(|b| {
                b["properties"]["template"]["scale"]["rules"] =
                    json!([{"name": "http", "http": {"metadata": {"concurrentRequests": "10"}}}]);
            }),
            "reader_scaling_invalid",
        );
        // An empty rule list is still manual.
        with_body(|b| b["properties"]["template"]["scale"]["rules"] = json!([])).unwrap();
        // A key in another letter case could be read by ARM instead.
        refused(
            with_body(|b| b["properties"]["template"]["scale"]["MaxReplicas"] = json!(9)),
            "reader_profile_invalid",
        );
        let mut bad = scaling();
        bad["min_replicas"] = json!(3);
        refused(Case::new(&profile(), &bad).run(), "reader_scaling_invalid");
    }

    #[test]
    fn case_fold_duplicate_resource_ids_are_refused() {
        refused(
            with(|d| {
                let twin = json!({
                    "id": env_id().replace("managedEnvironments", "MANAGEDENVIRONMENTS"),
                    "ownership": "verified",
                    "body": {"location": "westeurope"}
                });
                d["resources"].as_array_mut().unwrap().push(twin);
            }),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn writer_and_admin_roles_are_refused() {
        let arg = |from: &'static str, to: &'static str| {
            with_container(move |c| {
                let args = c["args"].as_array_mut().unwrap();
                let at = args.iter().position(|a| a == from).unwrap();
                args[at] = json!(to);
            })
        };
        refused(arg("reader", "writer"), "reader_role_unsafe");
        refused(arg("reader", "standalone"), "reader_role_unsafe");
        refused(arg("0.0.0.0:8080", "127.0.0.1:8080"), "reader_role_unsafe");
        refused(arg("0.0.0.0:8080", "0.0.0.0:0"), "reader_role_unsafe");
        refused(
            arg(DB, "/var/lib/vlite/other/database.vlite"),
            "reader_profile_invalid",
        );
        for extra in [
            &["--create-if-missing", "384"][..],
            &["--durability", "full"],
            &["--group-commit"],
            &["--grpc-bind", "0.0.0.0:9090"],
            &["--insecure-local"],
            &["--token-file", "/etc/vlite/token"],
            &["--authority-target-file", "/etc/vlite/a.json"],
            &["--tenant-deployments-file", "/etc/vlite/t.json"],
            &["--archive-policy-file", "/etc/vlite/p.json"],
            &["--ann-snapshot"],
            &["--serve-mode", "reader"],
            &["--serve-mode=reader"],
        ] {
            refused(
                with_container(|c| {
                    let args = c["args"].as_array_mut().unwrap();
                    args.extend(extra.iter().map(|a| json!(a)));
                }),
                "reader_role_unsafe",
            );
        }
        for remove in ["--allow-remote", "--serve-mode"] {
            refused(
                with_container(|c| {
                    let args = c["args"].as_array_mut().unwrap();
                    let at = args.iter().position(|a| a == remove).unwrap();
                    args.remove(at);
                    if remove == "--serve-mode" {
                        args.remove(at);
                    }
                }),
                "reader_role_unsafe",
            );
        }
        for (name, source) in [
            ("VLITE_ADMIN_DIR", json!({"value": "/var/lib/vlite/admin"})),
            ("VLITE_SERVE_MODE", json!({"value": "writer"})),
            ("VLITE_ADMIN_USERNAME", json!({"value": "root"})),
            ("VLITE_READ_ONLY_TOKEN", json!({"secretRef": "ro"})),
            ("vlite_admin_dir", json!({"secretRef": "x"})),
            ("vlite_auth_token", json!({"secretRef": "x"})),
            ("RUST_LOG", json!({"secretRef": "log"})),
        ] {
            refused(
                with_container(|c| {
                    let mut entry = source.clone();
                    entry["name"] = json!(name);
                    c["env"].as_array_mut().unwrap().push(entry);
                }),
                "reader_role_unsafe",
            );
        }
        refused(
            with_container(|c| {
                c["env"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "RUST_LOG", "value": "debug"}));
            }),
            "reader_role_unsafe",
        );
        refused(
            with_container(|c| {
                c["env"].as_array_mut().unwrap().remove(0);
            }),
            "reader_credential_unresolved",
        );
        refused(
            with_container(|c| c["env"][0]["secretRef"] = json!("Bad Ref")),
            "reader_credential_unresolved",
        );
        refused(
            with_container(|c| c["command"] = json!(["/bin/sh", "-c", "vlite-server"])),
            "reader_role_unsafe",
        );
        refused(
            with_container(|c| c["Args"] = json!(["x"])),
            "reader_role_unsafe",
        );
        refused(
            with_container(|c| c["image"] = json!("contoso.azurecr.io/vlite:latest")),
            "reader_role_unsafe",
        );
        // A sidecar beside the delivered layout is refused by the layout's
        // one-container rule, even when the sidecar itself mounts nothing.
        refused(
            with_body(|b| {
                let containers = b["properties"]["template"]["containers"]
                    .as_array_mut()
                    .unwrap();
                let mut sidecar = containers[0].clone();
                sidecar.as_object_mut().unwrap().remove("volumeMounts");
                containers.push(sidecar);
            }),
            "reader_profile_invalid",
        );
        refused(
            with_body(|b| {
                let mut init = b["properties"]["template"]["containers"][0].clone();
                init.as_object_mut().unwrap().remove("volumeMounts");
                b["properties"]["template"]["initContainers"] = json!([init]);
            }),
            "reader_role_unsafe",
        );
        // A second container or an init container that mounts the layout is
        // an extra mount, refused before the role is read.
        for key in ["containers", "initContainers"] {
            refused(
                with_body(|b| {
                    let extra = b["properties"]["template"]["containers"][0].clone();
                    let template = b["properties"]["template"].as_object_mut().unwrap();
                    match template.get_mut(key).and_then(Value::as_array_mut) {
                        Some(list) => list.push(extra),
                        None => {
                            template.insert(key.into(), json!([extra]));
                        }
                    }
                }),
                "reader_profile_invalid",
            );
        }
        // No storage other than the delivery slice's one layout.
        refused(
            with_body(|b| b["properties"]["template"]["volumes"] = json!([])),
            "reader_profile_invalid",
        );
        refused(
            with(|d| {
                d["resources"].as_array_mut().unwrap().push(json!({
                    "id": format!("{}/storages/data", env_id()),
                    "ownership": "verified",
                    "body": {"properties": {}}
                }));
            }),
            "reader_profile_invalid",
        );
        // A reader that writes set records is not isolated from the writer.
        refused(
            with_file(0, |c| c["isolated_pins"] = json!(false)),
            "reader_role_unsafe",
        );
        refused(
            with_file(0, |c| {
                c.as_object_mut().unwrap().remove("isolated_pins");
            }),
            "reader_role_unsafe",
        );
        // The shared control state is broader than the tenant's projection.
        refused(
            with_file(1, |c| {
                let projection = c["control_projection"]["store"].clone();
                c.as_object_mut().unwrap().remove("control_projection");
                c["control_state"] = projection;
            }),
            "reader_role_unsafe",
        );
    }

    #[test]
    fn sensitive_or_unresolved_file_references_are_refused() {
        refused(
            with_file(0, |c| c["shared_key_file"] = json!("/etc/vlite/key")),
            "reader_file_unresolved",
        );
        refused(
            with_file(1, |c| {
                c["control_projection"]["store"]["shared_key_file"] = json!("/etc/vlite/key")
            }),
            "reader_file_unresolved",
        );
        refused(
            with_file(0, |c| c["target_file"] = json!("/etc/vlite/missing.json")),
            "reader_file_unresolved",
        );
        refused(
            with_file(0, |c| c["target_file"] = json!(KEYS)),
            "reader_file_unresolved",
        );
        refused(
            with_file(1, |c| c["public_key_bundle_file"] = json!(TARGET)),
            "reader_file_unresolved",
        );
        refused(
            with_file(0, |c| {
                c["target_file"] = json!("etc/vlite/archive-target.json")
            }),
            "reader_file_unresolved",
        );
        refused(
            with_file(0, |c| {
                c["target_file"] = json!("C:\\etc\\vlite\\archive-target.json")
            }),
            "reader_file_unresolved",
        );
        refused(
            with_container(|c| c["args"][4] = json!("/etc/vlite/missing.json")),
            "reader_file_unresolved",
        );
        refused(
            with_container(|c| c["args"][6] = json!(APPLY)),
            "reader_file_unresolved",
        );
        // Every retained file path is absolute POSIX, once, and referenced.
        for path in [
            "relative.json",
            "/etc/vlite/../reader-apply.json",
            "/etc/vlite/./x.json",
            "/etc//vlite/x.json",
            "/etc/vlite/",
            "/etc\\vlite\\x.json",
            "/etc/vlite/x .json",
        ] {
            refused(
                with(|d| d["files"][0]["path"] = json!(path)),
                "reader_file_unresolved",
            );
        }
        refused(
            with(|d| {
                let extra = d["files"][2].clone();
                d["files"].as_array_mut().unwrap().push(extra);
            }),
            "reader_profile_invalid",
        );
        refused(
            with(|d| {
                let mut extra = d["files"][2].clone();
                extra["path"] = json!("/etc/vlite/unused.json");
                d["files"].as_array_mut().unwrap().push(extra);
            }),
            "reader_file_unresolved",
        );
        // Retained files never live in the writable follower directory.
        refused(
            with(|d| {
                d["files"][3]["path"] = json!("/data/keys.json");
                d["files"][1]["content"]["public_key_bundle_file"] = json!("/data/keys.json");
            }),
            "reader_profile_invalid",
        );
        // Storage targets: managed identity on the default endpoint only.
        refused(
            with_file(2, |c| c["auth"] = json!("emulator_shared_key")),
            "reader_profile_invalid",
        );
        refused(
            with_file(2, |c| {
                c["endpoint"] = json!("https://example.blob.core.windows.net")
            }),
            "reader_profile_invalid",
        );
        refused(
            with_file(2, |c| c["prefix"] = json!("../t1/")),
            "reader_profile_invalid",
        );
        refused(
            with_file(3, |c| c["keys"] = json!([])),
            "reader_profile_invalid",
        );
        refused(
            with_file(1, |c| {
                c["control_projection"]["store"]["object"] = json!("owner.json")
            }),
            "reader_profile_invalid",
        );
        refused(
            with_file(1, |c| c["poll_interval_ms"] = json!(30000)),
            "reader_profile_invalid",
        );
        refused(
            with_file(0, |c| c["poll_interval_ms"] = json!(30000)),
            "reader_profile_invalid",
        );
        refused(
            with_file(0, |c| c["capacity_bytes"] = json!(0)),
            "reader_profile_invalid",
        );
        refused(
            with_file(0, |c| {
                c["follower_dir"] = json!("/var/lib/vlite/../follower")
            }),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn refusals_never_echo_content() {
        // `refused` asserts the sentinel is absent from every message; these
        // plant it in each kind of field.
        refused(
            with(|d| d["reader_app_id"] = json!(format!("{SUB}/containerApps/{SENTINEL}/x"))),
            "reader_profile_invalid",
        );
        refused(
            with(|d| d["endpoint"] = json!(format!("https://{SENTINEL}.example/x"))),
            "reader_endpoint_invalid",
        );
        refused(
            with_container(|c| c["args"].as_array_mut().unwrap().push(json!(SENTINEL))),
            "reader_role_unsafe",
        );
        refused(
            with_container(|c| c["env"][1] = json!({"name": SENTINEL, "secretRef": "x"})),
            "reader_role_unsafe",
        );
        refused(
            with_file(0, |c| c["target_file"] = json!(format!("/etc/{SENTINEL}"))),
            "reader_file_unresolved",
        );
        refused(
            with_body(|b| {
                b["properties"]["template"]["containers"][0]["args"][0] =
                    json!(format!("--token={SENTINEL}"))
            }),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn every_writer_anchor_must_be_a_container_app_id() {
        let mut case = base();
        // A trailing slash (or any malformed anchor) must not make an alias
        // of the reader app look distinct.
        for bad in [
            format!("{}/", reader_app()),
            format!("{}/", writer_app()),
            env_id(),
            String::new(),
            "t1-writer".into(),
            format!("{} ", writer_app()),
        ] {
            case.writers = vec![writer_app(), bad];
            let error = refused(case.run(), "reader_anchor_unavailable");
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        case.writers = vec![reader_app().to_ascii_uppercase()];
        refused(case.run(), "reader_app_mismatch");
    }

    #[test]
    fn storage_targets_bind_to_the_trusted_writer_archive() {
        let mut case = base();
        case.archive = None;
        let error = refused(case.run(), "reader_archive_unavailable");
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        let edits: [fn(&mut Archive); 6] = [
            |a| a.tenant_id = "fedcba9876543210fedcba9876543210".into(),
            |a| a.account = "t2archive".into(),
            |a| a.container = "other".into(),
            |a| a.coordination_container = None,
            |a| a.coordination_container = Some("coordination-2".into()),
            |a| a.prefix = "tenants/t2/".into(),
        ];
        for edit in edits {
            let mut case = base();
            let mut archive = archive();
            edit(&mut archive);
            case.archive = Some(archive);
            let error = refused(case.run(), "reader_archive_mismatch");
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        // A syntactically valid managed-identity target elsewhere is refused.
        refused(
            with_file(2, |c| c["account"] = json!("t2archive")),
            "reader_archive_mismatch",
        );
        refused(
            with_file(2, |c| c["prefix"] = json!("tenants/t1/sub/")),
            "reader_archive_mismatch",
        );
        refused(
            with_file(2, |c| {
                c.as_object_mut().unwrap().remove("coordination_container");
            }),
            "reader_archive_mismatch",
        );
        // The projection store's target is bound to the record's control
        // projection, not merely to some valid location.
        refused(
            with(|d| {
                let mut other = d["files"][4].clone();
                other["path"] = json!("/etc/vlite/projection-target.json");
                other["content"]["account"] = json!("t2archive");
                d["files"].as_array_mut().unwrap().push(other);
                d["files"][1]["content"]["control_projection"]["store"]["target_file"] =
                    json!("/etc/vlite/projection-target.json");
            }),
            "reader_projection_mismatch",
        );
        // ha-reader-identity-contract: both targets name the one reader
        // identity, and it is the approved one.
        const OTHER: &str = "01234567-89ab-cdef-0123-456789abcdef";
        refused(
            with_file(2, |c| c["client_id"] = json!(OTHER)),
            "reader_input_binding_mismatch",
        );
        refused(
            with_file(4, |c| c["client_id"] = json!(OTHER)),
            "reader_input_binding_mismatch",
        );
        refused(
            with(|d| {
                d["files"][2]["content"]["client_id"] = json!(OTHER);
                d["files"][4]["content"]["client_id"] = json!(OTHER);
            }),
            "reader_profile_unapproved",
        );
    }

    /// The control target comes from the tenant's authoritative record
    /// (the same one that binds the archive), never from the archive or
    /// the reader's own files.
    #[test]
    fn control_target_is_exactly_the_record_bound_projection() {
        assert!(base().run().is_ok());
        // At the archive's own location (no longer an implied projection).
        let error = refused(
            with_file(4, |target| *target = files()[2]["content"].clone()),
            "reader_projection_mismatch",
        );
        assert_eq!(error.status, StatusCode::CONFLICT);
        let edits: [fn(&mut Value); 5] = [
            |target| target["account"] = json!("t2archive"),
            |target| target["container"] = json!("other"),
            |target| target["coordination_container"] = json!("coordination-2"),
            |target| {
                target
                    .as_object_mut()
                    .unwrap()
                    .remove("coordination_container");
            },
            |target| target["prefix"] = json!("tenants/t2/"),
        ];
        for edit in edits {
            let error = refused(with_file(4, edit), "reader_projection_mismatch");
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        // The record binds the projection elsewhere: the profile cannot
        // follow it to the location the files name.
        let mut case = base();
        case.archive = Some(Archive {
            control_projection: Some(ProjectionTarget {
                container: "control-2".into(),
                ..projection()
            }),
            ..archive()
        });
        refused(case.run(), "reader_projection_mismatch");
        // No record-bound projection: refused whatever the files name.
        let mut case = base();
        case.archive = Some(Archive {
            control_projection: None,
            ..archive()
        });
        let error = refused(case.run(), "reader_projection_unbound");
        assert_eq!(error.status, StatusCode::CONFLICT);
    }

    // ----------------------------------- ha-reader-identity-contract

    /// An identity other than exactly one user-assigned identity is
    /// refused, never resolved unchecked.
    #[test]
    fn a_reader_identity_other_than_one_user_assigned_identity_is_refused() {
        for identity in [
            json!({"type": "SystemAssigned"}),
            json!({"type": "None"}),
            json!("UserAssigned"),
            json!({"type": "SystemAssigned,UserAssigned", "userAssignedIdentities": {READER_MI: {}}}),
            json!({"type": "userassigned", "userAssignedIdentities": {READER_MI: {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI: {}, WRITER_MI: {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI: {"clientId": READER_CLIENT}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI: null}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI: {}}, "principalId": READER_CLIENT}),
            json!({"type": "UserAssigned", "useRAssignedIdentities": {READER_MI: {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {format!("{SUB}/containerApps/t1-reader"): {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {format!("{READER_MI}/x"): {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI.replace("t1-reader", "t1 reader"): {}}}),
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI.replace("/rg-t1/", "//"): {}}}),
        ] {
            refused(
                with_body(|b| b["identity"] = identity),
                "reader_profile_invalid",
            );
        }
        refused(
            with_body(|b| {
                b.as_object_mut().unwrap().remove("identity");
            }),
            "reader_profile_invalid",
        );
        // A twin spelling ARM may read instead is ambiguous.
        refused(
            with_body(|b| b["Identity"] = json!({"type": "SystemAssigned"})),
            "reader_profile_invalid",
        );
    }

    #[test]
    fn the_declared_identity_resolves_and_must_be_the_approved_one() {
        let resolved = base().run().unwrap();
        assert_eq!(resolved.identity, reader_identity());
        // ARM resource IDs compare in any letter case.
        let mut recased = base();
        recased.profile = serde_json::to_vec(&{
            let mut doc = profile();
            doc["resources"][1]["body"]["identity"]["userAssignedIdentities"] =
                json!({READER_MI.to_ascii_uppercase(): {}});
            doc
        })
        .unwrap();
        recased.run().unwrap();
        // Another identity, though well formed, is not the approved one.
        let other = READER_MI.replace("t1-reader", "t1-reader-2");
        refused(
            with_body(|b| {
                b["identity"]["userAssignedIdentities"] = json!({other.clone(): {}});
            }),
            "reader_profile_unapproved",
        );
        let case = base();
        for identity in [
            Identity {
                resource_id: other.clone(),
                client_id: READER_CLIENT.into(),
            },
            Identity {
                resource_id: READER_MI.into(),
                client_id: WRITER_CLIENT.replace('a', "b"),
            },
            Identity {
                resource_id: READER_MI.into(),
                client_id: READER_CLIENT.to_ascii_uppercase(),
            },
        ] {
            let approval = Approval {
                identity,
                ..case.approval()
            };
            refused(
                resolve(
                    &case.loaded(),
                    &case.writers,
                    case.archive.as_ref(),
                    Some(&approval),
                ),
                "reader_profile_unapproved",
            );
        }
    }

    #[test]
    fn a_reader_identity_must_be_none_of_the_writer_identities() {
        let shared = |writer: Identity| {
            let mut case = base();
            let mut archive = archive();
            archive.writer_identities.push(writer);
            case.archive = Some(archive);
            case.run()
        };
        for writer in [
            reader_identity(),
            Identity {
                resource_id: READER_MI.to_ascii_lowercase(),
                client_id: WRITER_CLIENT.replace('a', "c"),
            },
            Identity {
                resource_id: WRITER_MI.replace("t1-writer", "t1-writer-2"),
                client_id: READER_CLIENT.into(),
            },
        ] {
            let error = refused(shared(writer), "reader_identity_shared");
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
    }

    #[test]
    fn writer_identities_must_be_known_to_resolve() {
        let edits: [fn(&mut Archive); 3] = [
            |a| a.writer_identities.clear(),
            |a| a.writer_identities[0].client_id = WRITER_CLIENT.to_ascii_uppercase(),
            |a| a.writer_identities[0].resource_id = writer_app(),
        ];
        for edit in edits {
            let mut case = base();
            let mut archive = archive();
            edit(&mut archive);
            case.archive = Some(archive);
            let error = refused(case.run(), "reader_identity_unanchored");
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
    }

    /// Identity resource IDs follow ARM's naming rules, not merely its path
    /// shape: a GUID subscription, a valid resource group and a valid
    /// user-assigned identity name, else ARM would refuse what was approved.
    #[test]
    fn identity_resource_ids_follow_arm_naming_rules() {
        let id = |sub: &str, group: &str, name: &str| {
            format!(
                "/subscriptions/{sub}/resourceGroups/{group}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/{name}"
            )
        };
        const S: &str = "00000000-0000-0000-0000-000000000000";
        let long = "n".repeat(128);
        for valid in [
            id(S, "rg-t1", "t1-reader"),
            id(S, "Rg.(1)_x", "Reader_Id-1"),
            id(S, &"g".repeat(90), "abc"),
            id(S, "g", &long),
            id(&S.to_ascii_uppercase().replace('0', "A"), "g", "0ab"),
            id(S, "g", "n1")
                .replace("subscriptions", "SUBSCRIPTIONS")
                .replace("Microsoft.ManagedIdentity", "microsoft.managedidentity")
                .replace("n1", "n12"),
        ] {
            assert!(user_assigned(&valid), "{valid}");
        }
        let mut invalid = vec![
            id("not-a-guid", "rg", "reader"),
            id("00000000000000000000000000000000", "rg", "reader"),
            id("g0000000-0000-0000-0000-000000000000", "rg", "reader"),
            id(S, "rg.", "reader"),
            id(S, &"g".repeat(91), "reader"),
            id(S, "rg!", "reader"),
            id(S, "r%67", "reader"),
            id(S, "..", "reader"),
            id(S, "rg\u{e9}", "reader"),
            id(S, "rg", "ab"),
            id(S, "rg", &format!("{long}n")),
            id(S, "rg", "-reader"),
            id(S, "rg", "_reader"),
            id(S, "rg", "rea.der"),
            id(S, "rg", "rea%64er"),
            id(S, "rg", "read\u{e9}r"),
            id(S, "rg", "reader?x=1"),
        ];
        invalid.push(invalid[0].replace("ManagedIdentity", "App"));
        for bad in &invalid {
            assert!(!user_assigned(bad), "{bad}");
        }
        let bad = invalid[0].clone();
        // In the retained body, the generator's spec and the writer anchor.
        refused(
            with_body(|b| {
                b["identity"]["userAssignedIdentities"] = json!({bad.clone(): {}});
            }),
            "reader_profile_invalid",
        );
        let mut input = spec(7);
        input.identity.resource_id = bad.clone();
        assert_eq!(
            generate(&input).err().map(|e| e.code),
            Some("reader_profile_invalid")
        );
        let mut case = base();
        let mut anchored = archive();
        anchored.writer_identities[0].resource_id = id("not-a-guid", "rg-t1", "t1-writer");
        case.archive = Some(anchored);
        refused(case.run(), "reader_identity_unanchored");
        // A representative valid identity is generated, retained and
        // resolved as approved, its exact spelling kept.
        let mut input = spec(7);
        input.identity.resource_id = id(S, "Rg.(1)_x", "Reader_Id-1");
        let generated = generate(&input).unwrap();
        let case = generated_case(&generated);
        let approval = Approval {
            identity: input.identity.clone(),
            ..case.approval()
        };
        let resolved = resolve(
            &case.loaded(),
            &case.writers,
            case.archive.as_ref(),
            Some(&approval),
        )
        .unwrap();
        assert_eq!(resolved.identity, input.identity);
    }
    #[test]
    fn identity_client_ids_must_be_canonical_guids() {
        for bad in [
            "-".repeat(36),
            "0123456789abcdef0123456789abcdef0123".into(),
            "01234567-89ab-cdef-0123456789abcdef-".into(),
            "0123456789-ab-cdef-0123-456789abcdef".into(),
            "01234567-89ab-cdef-0123-456789abcdeg".into(),
            READER_CLIENT.to_ascii_uppercase(),
        ] {
            refused(
                with_file(2, |c| c["client_id"] = json!(bad)),
                "reader_profile_invalid",
            );
        }
        // A target without the reader identity's client ID is refused.
        for index in [2, 4] {
            refused(
                with_file(index, |c| {
                    c.as_object_mut().unwrap().remove("client_id");
                }),
                "reader_profile_invalid",
            );
        }
    }

    #[test]
    fn projected_files_never_nest_in_each_other_or_the_follower_directory() {
        let moved = |path: &'static str| {
            move |d: &mut Value| {
                d["files"][3]["path"] = json!(path);
                d["files"][1]["content"]["public_key_bundle_file"] = json!(path);
            }
        };
        // Equal to, an ancestor of, or inside the follower directory.
        for path in ["/data", "/data/reader-a/database.vlite"] {
            refused(with(moved(path)), "reader_profile_invalid");
        }
        // One projected file the ancestor of another.
        refused(
            with(moved("/run/vlite/reader.json/keys.json")),
            "reader_profile_invalid",
        );
        refused(with(moved("/run")), "reader_profile_invalid");
        // A sibling whose name merely shares a prefix does not nest, but is
        // still not the bundle's projected secret file.
        for path in ["/data-keys.json", "/run/vlite/reader.json.keys"] {
            refused(with(moved(path)), "reader_file_undelivered");
        }
    }

    // ------------------------------------------- the delivery slice (offline)

    #[test]
    fn the_retained_profile_declares_its_one_layout_and_its_approved_digests() {
        let case = base();
        let resolved = case.run().unwrap();
        let (volumes, mounts) = aca::delivery_for_test(1);
        let doc: Value = serde_json::from_slice(&case.profile).unwrap();
        // The retained body is the desired body, declarations included.
        let body = &resolved.profile.bodies()[&reader_app()];
        assert_eq!(body, &doc["resources"][1]["body"]);
        assert_eq!(body["properties"]["template"]["volumes"], volumes);
        assert_eq!(
            body["properties"]["template"]["containers"][0]["volumeMounts"],
            mounts
        );
        let digests: BTreeMap<String, String> = resolved
            .delivery
            .projections
            .iter()
            .map(|(reference, path)| {
                let file = resolved.files.iter().find(|f| f.path == *path).unwrap();
                (reference.clone(), sha(&file.bytes))
            })
            .collect();
        assert_eq!(digests, case.approval().delivery);
        assert_eq!(
            digests.keys().cloned().collect::<Vec<_>>(),
            [
                "archive-target-g1",
                "backend-trust-g1",
                "control-target-g1",
                "reader-config-g1",
                "verify-g1"
            ]
        );
        // A later generation resolves against its own declaration.
        let resolved = with_body(|b| {
            let (volumes, mounts) = aca::delivery_for_test(7);
            b["properties"]["template"]["volumes"] = volumes;
            b["properties"]["template"]["containers"][0]["volumeMounts"] = mounts;
        })
        .unwrap();
        assert_eq!(resolved.delivery.generation, 7);
    }

    #[test]
    fn an_undeclared_or_misplaced_delivery_is_refused() {
        // No declaration at all: nothing delivers the retained files.
        refused(
            with_body(|b| {
                let template = b["properties"]["template"].as_object_mut().unwrap();
                template.remove("volumes");
                template["containers"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("volumeMounts");
            }),
            "reader_file_undelivered",
        );
        // Only one half of the layout, a wrong source or an extra volume.
        refused(
            with_body(|b| {
                b["properties"]["template"]
                    .as_object_mut()
                    .unwrap()
                    .remove("volumes");
            }),
            "reader_profile_invalid",
        );
        refused(
            with_body(|b| {
                b["properties"]["template"]["volumes"][1]["storageType"] = json!("AzureFile");
                b["properties"]["template"]["volumes"][1]["storageName"] = json!("writer-share");
            }),
            "reader_profile_invalid",
        );
        refused(
            with_body(|b| {
                b["properties"]["template"]["volumes"][0]["secrets"][2]["secretRef"] =
                    json!("backend-trust-g2");
            }),
            "reader_profile_invalid",
        );
        // A retained file read anywhere but its role's projection.
        let swap = |from: &'static str, to: &'static str| {
            with(move |d| {
                let text = serde_json::to_string(d).unwrap().replace(from, to);
                *d = serde_json::from_str(&text).unwrap();
            })
        };
        refused(
            swap(APPLY, "/run/vlite/reader-apply.json"),
            "reader_file_undelivered",
        );
        refused(
            swap(TRUST, "/etc/vlite/trust.json"),
            "reader_file_undelivered",
        );
        refused(
            swap(KEYS, "/run/vlite/keys/public-keys.json"),
            "reader_file_undelivered",
        );
        refused(
            swap(CONTROL_TARGET, "/run/vlite/control.json"),
            "reader_file_undelivered",
        );
        // The archive and control targets are distinct projections: the
        // archive's file can never serve as the control target, so the
        // record-bound location refuses it first.
        refused(
            with(|d| {
                d["files"].as_array_mut().unwrap().remove(4);
                d["files"][1]["content"]["control_projection"]["store"]["target_file"] =
                    json!(TARGET);
            }),
            "reader_projection_mismatch",
        );
        // Two role files swapped between their projected paths.
        refused(
            with(|d| {
                d["files"][2]["path"] = json!(CONTROL_TARGET);
                d["files"][4]["path"] = json!(TARGET);
                d["files"][0]["content"]["target_file"] = json!(CONTROL_TARGET);
                d["files"][1]["content"]["control_projection"]["store"]["target_file"] =
                    json!(TARGET);
            }),
            "reader_file_undelivered",
        );
        // The follower directory is the replica-local data volume.
        let follower = |dir: &'static str| {
            with(move |d| {
                d["files"][0]["content"]["follower_dir"] = json!(dir);
                d["resources"][1]["body"]["properties"]["template"]["containers"][0]["args"][0] =
                    json!(format!("{dir}/reader-a/database.vlite"));
            })
        };
        refused(
            follower("/var/lib/vlite/follower"),
            "reader_file_undelivered",
        );
        refused(follower("/database"), "reader_file_undelivered");
        follower("/data/follower").unwrap();
    }

    #[test]
    fn the_token_never_references_a_projected_file_secret() {
        refused(
            with_container(|c| c["env"][0]["secretRef"] = json!("reader-config-g1")),
            "reader_role_unsafe",
        );
        refused(
            with_container(|c| c["env"][0]["secretRef"] = json!("verify-g1")),
            "reader_role_unsafe",
        );
    }

    #[test]
    fn the_approval_pins_every_projected_secret_and_its_content() {
        let case = base();
        let approved = case.approval();
        let edits: [fn(&mut Approval); 5] = [
            |a| a.delivery.clear(),
            |a| {
                a.delivery.insert("extra-g1".into(), "0".repeat(64));
            },
            |a| {
                a.delivery.remove("verify-g1");
            },
            |a| {
                let digest = a.delivery.remove("verify-g1").unwrap();
                a.delivery.insert("verify-g2".into(), digest);
            },
            |a| {
                a.delivery.insert("reader-config-g1".into(), "0".repeat(64));
            },
        ];
        for edit in edits {
            let mut approval = approved.clone();
            edit(&mut approval);
            let error = refused(
                resolve(
                    &case.loaded(),
                    &case.writers,
                    Some(&archive()),
                    Some(&approval),
                ),
                "reader_delivery_unapproved",
            );
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        // Approved content is the retained file's: changed bytes under the
        // old approval are refused.
        let mut doc = profile();
        doc["files"][0]["content"]["poll_interval_ms"] = json!(999);
        let changed = Case::new(&doc, &scaling());
        let mut approval = changed.approval();
        approval.delivery = approved.delivery.clone();
        refused(
            resolve(
                &changed.loaded(),
                &changed.writers,
                Some(&archive()),
                Some(&approval),
            ),
            "reader_delivery_unapproved",
        );
    }

    #[test]
    fn duplicate_intents_keep_their_existing_identity() {
        let ops = Operations::new(Arc::new(Memory::default()), "provisioning");
        let case = base();
        let payload = fleet(&case.profile, &case.scaling, 1, 2, ReadRouting::WriterOnly);
        let contents = [case.profile.clone(), case.scaling.clone()];
        let first = ops
            .accept("admin-1", "readers-1", &payload, &contents, 1)
            .unwrap();
        let again = ops
            .accept("admin-1", "readers-1", &payload, &contents, 2)
            .unwrap();
        assert!(!first.duplicate && again.duplicate);
        assert_eq!(first.intent, again.intent);
        let mut doc = profile();
        doc["endpoint"] = json!("https://t1-reader-b.internal.contoso.example");
        let other = serde_json::to_vec(&doc).unwrap();
        let changed = fleet(&other, &case.scaling, 1, 2, ReadRouting::WriterOnly);
        let error = ops
            .accept(
                "admin-1",
                "readers-1",
                &changed,
                &[other, case.scaling.clone()],
                3,
            )
            .unwrap_err();
        assert_eq!(error.code, "operation_request_conflict");
        let loaded = ops.load(&first.intent.operation_id).unwrap();
        let resolved = resolve(
            &loaded,
            &case.writers,
            Some(&archive()),
            Some(&case.approval()),
        )
        .unwrap();
        assert_eq!(resolved.reader_profile, sha(&case.profile));
    }

    // ---------------------------------- ha-reader-profile-generation

    /// The explicit generation inputs of this module's tenant, at secret
    /// generation `generation`.
    fn spec(generation: u64) -> Spec {
        Spec {
            encrypted_operation: None,
            tenant_id: TENANT.into(),
            reader_app_id: reader_app(),
            environment_id: env_id(),
            location: "westeurope".into(),
            endpoint: ENDPOINT.into(),
            audience: AUDIENCE.into(),
            image: image(),
            generation,
            token_secret_ref: TOKEN_REF.into(),
            projection_deployment_id: None,
            min_replicas: 1,
            max_replicas: 2,
            cpu: 0.5,
            memory: "1Gi".into(),
            capacity_bytes: 1_073_741_824,
            staleness_bound_ms: 30000,
            reader_poll_interval_ms: 1000,
            s_ctl_ms: 30000,
            poll_interval_ms: 1000,
            skew_ms: 5000,
            max_lifetime_ms: 300000,
            readiness_propagation_ms: 10000,
            control_object: "control/t1.json".into(),
            archive: archive(),
            identity: reader_identity(),
            public_keys: bundle(),
        }
    }

    /// A case over exactly the generated bytes (never re-serialized).
    fn generated_case(generated: &Generated) -> Case {
        Case {
            profile: generated.profile.clone(),
            scaling: generated.scaling.clone(),
            ..base()
        }
    }

    /// The generated profile document, changed by `edit`, as a case whose
    /// approval pins the changed bytes (so a refusal is validation's).
    fn generated_with(edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        let generated = generate(&spec(7)).unwrap();
        let mut doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        edit(&mut doc);
        Case::new(&doc, &serde_json::from_slice(&generated.scaling).unwrap()).run()
    }

    fn generated_body(doc: &mut Value) -> &mut Value {
        let reader = doc["reader_app_id"].clone();
        let app = doc["resources"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["id"] == reader)
            .unwrap();
        &mut app["body"]
    }

    /// The complete generated pair is retained through the real operation
    /// store and resolves through the real resolver, bytes and digests
    /// unchanged, with test-only trusted evidence. Its reader layout is
    /// the one `templates.ps1` generated before W-AUTH (batch 74), its
    /// command line the reader template's then (a retained legacy contract;
    /// the current template is `the_current_generated_reader_template_resolves`),
    /// and the production adapter still refuses it: a declaration is not a
    /// materialized source.
    #[test]
    fn a_generated_reader_profile_is_retained_and_resolves_strictly() {
        let input = spec(7);
        let generated = generate(&input).unwrap();
        assert_eq!(generate(&input).unwrap(), generated, "deterministic");
        let case = generated_case(&generated);
        let ops = Operations::new(Arc::new(Memory::default()), "provisioning");
        let payload = fleet(&case.profile, &case.scaling, 1, 2, ReadRouting::WriterOnly);
        let accepted = ops
            .accept(
                "admin-1",
                "readers-generated",
                &payload,
                &[generated.profile.clone(), generated.scaling.clone()],
                1,
            )
            .unwrap();
        let loaded = ops.load(&accepted.intent.operation_id).unwrap();
        assert_eq!(loaded.contents[&sha(&generated.profile)], generated.profile);
        let resolved = resolve(
            &loaded,
            &case.writers,
            Some(&archive()),
            Some(&case.approval()),
        )
        .unwrap();
        assert_eq!(resolved.reader_profile, sha(&generated.profile));
        assert_eq!(resolved.scaling_rule, sha(&generated.scaling));
        assert_eq!(resolved.reader.resource, reader_app());
        assert_eq!(resolved.environment_id, env_id());
        assert_eq!(resolved.token_secret_ref, TOKEN_REF);
        assert_eq!((resolved.min_replicas, resolved.max_replicas), (1, 2));
        assert_eq!(resolved.delivery.generation, 7);
        assert_eq!(resolved.files.len(), aca::READER_PROJECTIONS.len());
        assert_eq!(resolved.identity, reader_identity());
        let body = &resolved.profile.bodies()[&reader_app()];
        assert_eq!(
            body["identity"],
            json!({"type": "UserAssigned", "userAssignedIdentities": {READER_MI: {}}})
        );
        let targets: Vec<&ProjectedFile> = resolved
            .files
            .iter()
            .filter(|f| f.kind == FileKind::StorageTarget)
            .collect();
        assert_eq!(targets.len(), 2);
        for target in &targets {
            let content: Value = serde_json::from_slice(&target.bytes).unwrap();
            assert_eq!(content["client_id"], json!(READER_CLIENT));
        }
        // The control target is the record's projection; the archive
        // target is the archive: never one derived from the other.
        let at = |path: &str| -> Value {
            let file = targets.iter().find(|f| f.path == path).unwrap();
            serde_json::from_slice(&file.bytes).unwrap()
        };
        assert_eq!(
            at(CONTROL_TARGET),
            json!({
                "account": "t1archive",
                "container": "control",
                "coordination_container": "control-coordination",
                "prefix": "tenants/t1/",
                "auth": "managed_identity",
                "client_id": READER_CLIENT
            })
        );
        assert_eq!(at(TARGET)["container"], json!("sets"));
        // A projection without a coordination container is emitted
        // without one, and resolves only against that same record.
        let record = Archive {
            control_projection: Some(ProjectionTarget {
                coordination_container: None,
                ..projection()
            }),
            ..archive()
        };
        let bare = generate(&Spec {
            archive: record.clone(),
            ..spec(7)
        })
        .unwrap();
        refused(generated_case(&bare).run(), "reader_projection_mismatch");
        let bare = Case {
            archive: Some(record),
            ..generated_case(&bare)
        }
        .run()
        .unwrap();
        let control = bare
            .files
            .iter()
            .find(|f| f.path == CONTROL_TARGET)
            .unwrap();
        let control: Value = serde_json::from_slice(&control.bytes).unwrap();
        assert!(control.get("coordination_container").is_none());
        assert_eq!(body["properties"]["managedEnvironmentId"], json!(env_id()));
        assert!(body["properties"].get("environmentId").is_none());
        assert!(body["properties"]["configuration"].get("secrets").is_none());
        let template = &body["properties"]["template"];
        assert_eq!(
            template["volumes"],
            serde_json::from_str::<Value>(aca::GENERATED_READER_VOLUMES).unwrap()
        );
        assert_eq!(
            template["containers"][0]["volumeMounts"],
            serde_json::from_str::<Value>(aca::GENERATED_READER_MOUNTS).unwrap()
        );
        // `New-VLiteHaAppTemplate`'s reader arguments before W-AUTH (batch
        // 74), in its order; the current template's `--token-file` form is
        // generated with `projection_deployment_id`
        // (`the_current_generated_reader_template_resolves`).
        assert_eq!(
            template["containers"][0]["args"],
            json!([
                DB,
                "--serve-mode",
                "reader",
                "--bind",
                "0.0.0.0:8080",
                "--allow-remote",
                "--gateway-trust-file",
                TRUST,
                "--reader-apply-file",
                APPLY
            ])
        );
        let error = super::super::arm::ArmClient::new(
            resolved.profile.bodies().clone(),
            crate::server::cloud_backup::azure::IdentitySource::Imds,
            None,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "reader_secret_source_unproven");
        // Another generation is another exact, resolvable layout.
        let g8 = generate(&Spec {
            generation: 8,
            ..input
        })
        .unwrap();
        assert_ne!(g8.profile, generated.profile);
        assert_eq!(generated_case(&g8).run().unwrap().delivery.generation, 8);
    }

    /// The current reader template (`tests/fixtures/ha/reader-template-g7.json`,
    /// which `ha/test.ps1` compares with a fresh `New-VLiteHaReaderTemplate`).
    fn template() -> Value {
        serde_json::from_str(aca::GENERATED_READER_TEMPLATE).unwrap()
    }

    /// The fixture's env with its app name replaced by this module's reader
    /// app's (the binding must name the app it runs as).
    fn template_env() -> Value {
        let mut env = template()["env"].clone();
        for var in env.as_array_mut().unwrap() {
            if var["name"] == "VLITE_HA_PROJECTION_APP_NAME" {
                var["value"] = json!("t1-reader");
            }
        }
        env
    }

    /// The current-template inputs: the startup token's generation secret
    /// and the fixture's deployment.
    fn current(generation: u64) -> Spec {
        Spec {
            token_secret_ref: format!("backend-token-g{generation}"),
            projection_deployment_id: Some(template()["deployment_id"].as_str().unwrap().into()),
            ..spec(generation)
        }
    }

    #[test]
    fn encrypted_reader_registry_cannot_use_the_writer_identity() {
        let op = "a".repeat(32);
        let name = aca::bound_app_name(&op, "reader").unwrap();
        let mut input = current(7);
        input.reader_app_id = format!("{SUB}/containerApps/{name}");
        input.encrypted_operation = Some(op.clone());
        input.control_object = "control/projection.json".into();
        let generated = generate(&input).unwrap();
        let check = |identity: &str| {
            let mut doc: Value = serde_json::from_slice(&generated.profile).unwrap();
            generated_body(&mut doc)["properties"]["configuration"]["registries"] =
                json!([{"server":"contoso.azurecr.io","identity":identity}]);
            let case = Case::new(&doc, &serde_json::from_slice(&generated.scaling).unwrap());
            let mut loaded = case.loaded();
            loaded.intent.operation_id.clone_from(&op);
            let mut approval = case.approval();
            approval.key_secret_ref =
                Some(key_reference(&op, TENANT, &input.reader_app_id).unwrap());
            resolve(
                &loaded,
                &case.writers,
                case.archive.as_ref(),
                Some(&approval),
            )
        };
        check(&input.identity.resource_id).unwrap();
        refused(
            check(&input.archive.writer_identities[0].resource_id),
            "reader_role_unsafe",
        );
    }

    #[test]
    fn internal_reader_origin_binds_the_encrypted_app_and_verified_domain() {
        let op = "a".repeat(32);
        let name = aca::bound_app_name(&op, "reader").unwrap();
        let mut input = current(7);
        input.reader_app_id = format!("{SUB}/containerApps/{name}");
        input.encrypted_operation = Some(op.clone());
        input.control_object = "control/projection.json".into();
        let generated = generate(&input).unwrap();
        let mut doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        let scaling = serde_json::from_slice(&generated.scaling).unwrap();
        let check = |doc: &Value| {
            let case = Case::new(doc, &scaling);
            let mut loaded = case.loaded();
            loaded.intent.operation_id.clone_from(&op);
            let mut approval = case.approval();
            approval.key_secret_ref =
                Some(key_reference(&op, TENANT, &input.reader_app_id).unwrap());
            resolve(
                &loaded,
                &case.writers,
                case.archive.as_ref(),
                Some(&approval),
            )
        };
        let domain = "blue-1.westeurope.azurecontainerapps.io";
        let origin = format!("https://{name}.internal.{domain}");
        doc["endpoint"] = json!(origin);
        doc["resources"][0]["body"]["properties"] = json!({"defaultDomain": domain});
        refused(check(&doc), "reader_endpoint_invalid");
        doc["schema"] = json!("vlite.reader-profile/1-aca-internal");
        assert_eq!(check(&doc).unwrap().endpoint, origin);
        let mut changed = doc.clone();
        changed["files"][1]["content"]["control_projection"]["store"]["object"] =
            json!("control/sibling.json");
        refused(check(&changed), "reader_projection_mismatch");
        for bad in [
            format!("https://other.internal.{domain}"),
            format!("https://{name}.{domain}"),
            format!("{origin}:443"),
            format!("{origin}.example"),
            origin.replace("blue-1", "other"),
            "https://reader.contoso.example".into(),
        ] {
            let mut changed = doc.clone();
            changed["endpoint"] = json!(bad);
            refused(check(&changed), "reader_endpoint_invalid");
        }
        for bad in [
            "bad.extra.westeurope.azurecontainerapps.io",
            "blue-1.westus2.azurecontainerapps.io",
            "blue-1.westeurope.example",
            "-bad.westeurope.azurecontainerapps.io",
        ] {
            let mut changed = doc.clone();
            changed["endpoint"] = json!(format!("https://{name}.internal.{bad}"));
            changed["resources"][0]["body"]["properties"]["defaultDomain"] = json!(bad);
            refused(check(&changed), "reader_endpoint_invalid");
        }
        doc["resources"][0]["body"]["properties"] = json!({});
        refused(check(&doc), "reader_endpoint_invalid");
    }

    #[test]
    fn encrypted_reader_reference_binds_the_exact_approved_operation() {
        let op = "a".repeat(32);
        let app = aca::bound_app_name(&op, "reader").unwrap();
        let mut input = current(7);
        input.reader_app_id = format!("{SUB}/containerApps/{app}");
        input.endpoint = format!("https://{app}.internal.contoso.example");
        let digest = sha(format!(
            "vlite.reader-key/1\0{op}\0{TENANT}\0{}",
            input.reader_app_id.to_ascii_lowercase()
        )
        .as_bytes());
        let reference = format!("k{}-g1", &digest[..16]);
        input.encrypted_operation = Some(op.clone());
        assert_eq!(
            generate(&input).err().unwrap().code,
            "reader_projection_mismatch"
        );
        input.control_object = "control/projection.json".into();
        let generated = generate(&input).unwrap();
        let case = generated_case(&generated);
        let mut loaded = case.loaded();
        loaded.intent.operation_id.clone_from(&op);
        let check = |loaded: &Loaded, approval: &Approval| {
            resolve(loaded, &case.writers, case.archive.as_ref(), Some(approval))
        };
        let mut approval = case.approval();
        refused(check(&loaded, &approval), "reader_profile_unapproved");
        approval.key_secret_ref = Some(reference.clone());
        let resolved = check(&loaded, &approval).unwrap();
        assert_eq!(resolved.key_secret_ref.as_ref(), Some(&reference));
        assert_eq!(resolved.secrets.len(), 5);
        assert!(resolved.secrets.iter().all(|file| file.name != reference));
        let body = &resolved.profile.bodies()[&input.reader_app_id];
        let staged = |body: &Value| staged_key(body, &op, TENANT, &input.reader_app_id);
        assert_eq!(staged(body).unwrap(), Some(reference.clone()));
        for bad in [
            json!({"name":"VLITE_ENCRYPTION_KEY_HEX","value":SENTINEL}),
            json!({"name":"vlite_encryption_key_hex","secretRef":reference}),
            json!({"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"backend-token-g7"}),
            json!({"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"verify-g7"}),
        ] {
            let mut altered = body.clone();
            let env = altered["properties"]["template"]["containers"][0]["env"]
                .as_array_mut()
                .unwrap();
            env.push(bad.clone());
            assert!(token(Some(&json!(env))).is_err());
            env.pop();
            *env.iter_mut()
                .find(|v| v["name"] == "VLITE_ENCRYPTION_KEY_HEX")
                .unwrap() = bad;
            let error = staged(&altered).unwrap_err();
            assert!(!error.message.contains(SENTINEL));
        }
        loaded.intent.operation_id = "b".repeat(32);
        assert!(check(&loaded, &approval).is_err());
        input.projection_deployment_id = None;
        assert!(generate(&input).is_err());
        for bad in [Value::Null, json!(SENTINEL), json!("0".repeat(64))] {
            let mut doc = serde_json::to_value(&approval).unwrap();
            doc["key_secret_ref"] = bad;
            assert!(serde_json::from_value::<Approval>(doc).is_err());
        }
    }

    /// The generated profile with its reader container's layout, args and
    /// env replaced by the fixture's verbatim (app name aside), changed by
    /// `edit`, as a case whose approval pins the changed bytes.
    fn template_with(edit: impl FnOnce(&mut Value)) -> Result<Resolved, ApiError> {
        let generated = generate(&spec(7)).unwrap();
        let mut doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        let fixture = template();
        let body = generated_body(&mut doc);
        body["properties"]["template"]["volumes"] = fixture["volumes"].clone();
        let container = &mut body["properties"]["template"]["containers"][0];
        container["volumeMounts"] = fixture["volumeMounts"].clone();
        container["args"] = fixture["args"].clone();
        container["env"] = template_env();
        edit(&mut doc);
        Case::new(&doc, &serde_json::from_slice(&generated.scaling).unwrap()).run()
    }

    fn template_container(doc: &mut Value) -> &mut Value {
        &mut generated_body(doc)["properties"]["template"]["containers"][0]
    }

    /// R-WAUTH-READER-ADOPTION: the actual generated reader template (its
    /// startup token Secret volume, `--token-file` and projection-witness
    /// binding) resolves strictly, and the generator emits exactly it. The
    /// token is the layout's `backend-token-g<N>` secret, never a projected
    /// file's: not in the prepared payload or the approved projection
    /// digests. Production delivery is still refused.
    #[test]
    fn the_current_generated_reader_template_resolves() {
        let fixture = template();
        let resolved = template_with(|_| {}).unwrap();
        assert_eq!(resolved.token_secret_ref, "backend-token-g7");
        assert_eq!(resolved.delivery.token.as_deref(), Some("backend-token-g7"));
        assert_eq!(resolved.delivery.generation, 7);
        let mut names: Vec<&str> = resolved.secrets.iter().map(|s| s.name.as_str()).collect();
        assert!(!names.contains(&"backend-token-g7"));
        names.push(&resolved.token_secret_ref);
        let want: Vec<&str> = fixture["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap())
            .collect();
        assert_eq!(names, want);
        let body = &resolved.profile.bodies()[&reader_app()];
        assert_eq!(
            aca::reader_secret_names(body).unwrap(),
            want.iter().map(|s| s.to_string()).collect()
        );
        // The generator emits the template: same layout, args and env.
        let generated = generate(&current(7)).unwrap();
        let case = generated_case(&generated);
        assert!(!case.approval().delivery.contains_key("backend-token-g7"));
        let doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        let emitted = doc["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == json!(reader_app()))
            .unwrap();
        let template = &emitted["body"]["properties"]["template"];
        let container = &template["containers"][0];
        assert_eq!(template["volumes"], fixture["volumes"]);
        assert_eq!(container["volumeMounts"], fixture["volumeMounts"]);
        assert_eq!(container["args"], fixture["args"]);
        assert_eq!(container["env"], template_env());
        let resolved = case.run().unwrap();
        assert_eq!(resolved.token_secret_ref, "backend-token-g7");
        let error = super::super::arm::ArmClient::new(
            resolved.profile.bodies().clone(),
            crate::server::cloud_backup::azure::IdentitySource::Imds,
            None,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "reader_secret_source_unproven");
        // Another generation is another exact layout and token secret.
        let g8 = generated_case(&generate(&current(8)).unwrap())
            .run()
            .unwrap();
        assert_eq!(g8.token_secret_ref, "backend-token-g8");
        // The template naming its fixture app is not this reader's binding.
        refused(
            template_with(|doc| {
                template_container(doc)["env"] = fixture["env"].clone();
            }),
            "reader_input_binding_mismatch",
        );
        // An approval of the legacy env token does not approve the file.
        let generated = generate(&current(7)).unwrap();
        let case = generated_case(&generated);
        let approval = Approval {
            token_secret_ref: TOKEN_REF.into(),
            ..case.approval()
        };
        refused(
            resolve(
                &case.loaded(),
                &case.writers,
                Some(&archive()),
                Some(&approval),
            ),
            "reader_profile_unapproved",
        );
    }

    /// Every deviation from the current template's token source, token
    /// layout or projection binding is refused: two token sources, a file
    /// without its volume or a volume without its file, another path,
    /// secret, generation, order or item, and a binding that is partial,
    /// duplicated, recased, secret-sourced, non-canonical or names another
    /// role, app or generation. The generator refuses such inputs too.
    #[test]
    fn the_current_template_refuses_every_token_or_binding_deviation() {
        type Edit = Box<dyn FnOnce(&mut Value)>;
        let env = |edit: fn(&mut Vec<Value>)| -> Edit {
            Box::new(move |doc: &mut Value| {
                let env = template_container(doc)["env"].as_array_mut().unwrap();
                edit(env);
            })
        };
        let binding = |name: &'static str, value: Value| -> Edit {
            Box::new(move |doc: &mut Value| {
                for var in template_container(doc)["env"].as_array_mut().unwrap() {
                    if var["name"] == name {
                        var["value"] = value.clone();
                    }
                }
            })
        };
        let args = |edit: fn(&mut Vec<Value>)| -> Edit {
            Box::new(move |doc: &mut Value| {
                edit(template_container(doc)["args"].as_array_mut().unwrap());
            })
        };
        let volumes = |edit: fn(&mut Value)| -> Edit {
            Box::new(move |doc: &mut Value| {
                edit(&mut generated_body(doc)["properties"]["template"]["volumes"]);
            })
        };
        let mounts = |edit: fn(&mut Value)| -> Edit {
            Box::new(move |doc: &mut Value| edit(&mut template_container(doc)["volumeMounts"]))
        };
        let drop_token_file = |args: &mut Vec<Value>| {
            let at = args.iter().position(|a| a == "--token-file").unwrap();
            args.drain(at..at + 2);
        };
        let env_token = |env: &mut Vec<Value>| {
            env.push(json!({"name": "VLITE_AUTH_TOKEN", "secretRef": "backend-token-g7"}));
        };
        let cases: Vec<(&str, Edit, &str)> = vec![
            ("both sources", env(env_token), "reader_role_unsafe"),
            (
                "volume without file",
                args(drop_token_file),
                "reader_credential_unresolved",
            ),
            (
                "volume with env token",
                Box::new(move |doc: &mut Value| {
                    drop_token_file(template_container(doc)["args"].as_array_mut().unwrap());
                    env_token(template_container(doc)["env"].as_array_mut().unwrap());
                }),
                "reader_role_unsafe",
            ),
            (
                "file without volume",
                Box::new(|doc: &mut Value| {
                    let (volumes, mounts) = aca::reader_layout(7);
                    generated_body(doc)["properties"]["template"]["volumes"] = volumes;
                    template_container(doc)["volumeMounts"] = mounts;
                }),
                "reader_file_undelivered",
            ),
            (
                "other token path",
                args(|a| {
                    let at = a.iter().position(|a| a == "--token-file").unwrap();
                    a[at + 1] = json!("/run/vlite/backend.token");
                }),
                "reader_role_unsafe",
            ),
            (
                "token file twice",
                args(|a| {
                    a.push(json!("--token-file"));
                    a.push(json!("/run/vlite-token/backend.token"));
                }),
                "reader_role_unsafe",
            ),
            (
                "other token generation",
                volumes(|v| v[1]["secrets"][0]["secretRef"] = json!("backend-token-g8")),
                "reader_profile_invalid",
            ),
            (
                "other token secret",
                volumes(|v| v[1]["secrets"][0]["secretRef"] = json!("reader-admin-token")),
                "reader_profile_invalid",
            ),
            (
                "projected secret as token",
                volumes(|v| v[1]["secrets"][0]["secretRef"] = json!("verify-g7")),
                "reader_profile_invalid",
            ),
            (
                "other token item path",
                volumes(|v| v[1]["secrets"][0]["path"] = json!("token")),
                "reader_profile_invalid",
            ),
            (
                "extra token item",
                volumes(|v| {
                    let item = v[1]["secrets"][0].clone();
                    v[1]["secrets"].as_array_mut().unwrap().push(item);
                }),
                "reader_profile_invalid",
            ),
            (
                "swapped volumes",
                volumes(|v| v.as_array_mut().unwrap().swap(1, 2)),
                "reader_profile_invalid",
            ),
            (
                "other token mount",
                mounts(|m| m[1]["mountPath"] = json!("/run/vlite/token")),
                "reader_profile_invalid",
            ),
            (
                "token mount dropped",
                mounts(|m| {
                    m.as_array_mut().unwrap().remove(1);
                }),
                "reader_profile_invalid",
            ),
            (
                "writer role",
                binding("VLITE_HA_PROJECTION_ROLE", json!("writer")),
                "reader_role_unsafe",
            ),
            (
                "other generation",
                binding("VLITE_HA_PROJECTION_GENERATION", json!("8")),
                "reader_input_binding_mismatch",
            ),
            (
                "non-canonical generation",
                binding("VLITE_HA_PROJECTION_GENERATION", json!("07")),
                "reader_role_unsafe",
            ),
            (
                "other app",
                binding("VLITE_HA_PROJECTION_APP_NAME", json!("t2-reader")),
                "reader_input_binding_mismatch",
            ),
            (
                "uppercase app",
                binding("VLITE_HA_PROJECTION_APP_NAME", json!("T1-READER")),
                "reader_role_unsafe",
            ),
            (
                "bad deployment",
                binding("VLITE_HA_PROJECTION_DEPLOYMENT_ID", json!("Test_HA")),
                "reader_role_unsafe",
            ),
            (
                "partial binding",
                env(|e| {
                    e.pop();
                }),
                "reader_role_unsafe",
            ),
            (
                "duplicate binding",
                env(|e| {
                    let last = e[3].clone();
                    e.push(last);
                }),
                "reader_role_unsafe",
            ),
            (
                "recased binding name",
                // Unlisted env literals are refused as secret material.
                env(|e| e[2]["name"] = json!("vlite_ha_projection_role")),
                "reader_profile_invalid",
            ),
            (
                "secret-sourced binding",
                env(|e| {
                    e[2] = json!({"name": "VLITE_HA_PROJECTION_ROLE", "secretRef": "verify-g7"});
                }),
                "reader_role_unsafe",
            ),
        ];
        for (name, edit, code) in cases {
            let error = template_with(edit)
                .err()
                .unwrap_or_else(|| panic!("{name} resolved"));
            assert_eq!(error.code, code, "{name}: {}", error.message);
        }
        // The generator refuses the same deviations at the source.
        for (input, code) in [
            (
                Spec {
                    token_secret_ref: TOKEN_REF.into(),
                    ..current(7)
                },
                "reader_credential_unresolved",
            ),
            (
                Spec {
                    token_secret_ref: "backend-token-g8".into(),
                    ..current(7)
                },
                "reader_credential_unresolved",
            ),
            (
                Spec {
                    projection_deployment_id: Some("Test_HA".into()),
                    ..current(7)
                },
                "reader_profile_invalid",
            ),
            (
                Spec {
                    reader_app_id: format!("{SUB}/containerApps/T1-Reader"),
                    ..current(7)
                },
                "reader_profile_invalid",
            ),
        ] {
            assert_eq!(generate(&input).unwrap_err().code, code);
        }
    }

    /// Inputs the generator cannot turn into the supported shape are
    /// refused at the source, never emitted for the resolver to catch.
    /// ha-reader-materialization-contract: resolution prepares the ACA
    /// secret payload offline from the retained bytes themselves: one secret
    /// per projection, in layout order, named by the declared generation,
    /// its value the retained file's exact bytes and its SHA-256 the
    /// approved digest. The prepared names plus the token's reference are
    /// exactly the live secret set the read accepts. Preparation only: it
    /// writes nothing and proves no live secret's contents.
    #[test]
    fn resolution_prepares_the_approved_generation_secret_payload() {
        let generated = generate(&spec(7)).unwrap();
        let case = generated_case(&generated);
        let approval = case.approval();
        let resolved = resolve(
            &case.loaded(),
            &case.writers,
            Some(&archive()),
            Some(&approval),
        )
        .unwrap();
        let names: Vec<&str> = resolved.secrets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "archive-target-g7",
                "backend-trust-g7",
                "control-target-g7",
                "reader-config-g7",
                "verify-g7"
            ]
        );
        for (secret, (name, path)) in resolved.secrets.iter().zip(&resolved.delivery.projections) {
            assert_eq!((&secret.name, &secret.path), (name, path));
            let file = resolved.files.iter().find(|f| f.path == *path).unwrap();
            assert_eq!(secret.bytes, file.bytes, "exact retained bytes");
            assert_eq!(secret.sha256, sha256_hex(&file.bytes));
            assert_eq!(approval.delivery[name], secret.sha256);
            assert_ne!(secret.name, resolved.token_secret_ref);
        }
        // The prepared set is exactly what the live read accepts.
        let body = &resolved.profile.bodies()[&reader_app()];
        let live = |extra: Option<&str>, drop: usize| {
            let mut all: Vec<Value> = resolved
                .secrets
                .iter()
                .skip(drop)
                .map(|s| json!({"name": s.name}))
                .collect();
            all.push(json!({"name": resolved.token_secret_ref}));
            all.extend(extra.map(|name| json!({"name": name})));
            json!({"properties": {"configuration": {"secrets": all}}})
        };
        assert!(!aca::secret_drift(Some(body), &live(None, 0)));
        assert!(aca::secret_drift(Some(body), &live(None, 1)));
        assert!(aca::secret_drift(Some(body), &live(Some("verify-g6"), 0)));
    }
    /// Every reader secret name (each projection `<prefix>-g<N>` and the
    /// token's reference) is at most 20 characters, the conservative bound
    /// the first-party `az containerapp secret set` documentation states.
    /// An oversized generation is refused, never truncated or renamed, at
    /// the generator and in a submitted profile alike.
    #[test]
    fn reader_secret_names_fit_the_supported_twenty_character_bound() {
        // "archive-target-g9999" is 20 characters: the highest generation.
        let fitting = generate(&spec(9999)).unwrap();
        let resolved = generated_case(&fitting).run().unwrap();
        assert_eq!(resolved.delivery.generation, 9999);
        assert_eq!(resolved.secrets[0].name, "archive-target-g9999");
        assert!(resolved.secrets.iter().all(|s| s.name.len() <= 20));
        let error = generate(&spec(10000)).unwrap_err();
        assert_eq!(error.code, "reader_profile_invalid");
        refused(
            generated_with(|doc| {
                let (volumes, mounts) = aca::delivery_for_test(10000);
                let body = generated_body(doc);
                body["properties"]["template"]["volumes"] = volumes;
                body["properties"]["template"]["containers"][0]["volumeMounts"] = mounts;
            }),
            "reader_profile_invalid",
        );
        // The token reference: 20 characters resolve, 21 are refused.
        let token = |name: &str| {
            let mut input = spec(7);
            input.token_secret_ref = name.into();
            input
        };
        let twenty = "reader-admin-token20";
        let generated = generate(&token(twenty)).unwrap();
        let case = generated_case(&generated);
        let approval = Approval {
            token_secret_ref: twenty.into(),
            ..case.approval()
        };
        let resolved = resolve(
            &case.loaded(),
            &case.writers,
            Some(&archive()),
            Some(&approval),
        );
        assert_eq!(resolved.unwrap().token_secret_ref, twenty);
        let long = "reader-admin-token-21";
        let error = generate(&token(long)).unwrap_err();
        assert_eq!(error.code, "reader_credential_unresolved");
        let mut doc: Value = serde_json::from_slice(&generated.profile).unwrap();
        let env = &mut generated_body(&mut doc)["properties"]["template"]["containers"][0]["env"];
        for var in env.as_array_mut().unwrap() {
            if var["name"] == "VLITE_AUTH_TOKEN" {
                var["secretRef"] = json!(long);
            }
        }
        let case = Case::new(&doc, &serde_json::from_slice(&generated.scaling).unwrap());
        let approval = Approval {
            token_secret_ref: long.into(),
            ..case.approval()
        };
        refused(
            resolve(
                &case.loaded(),
                &case.writers,
                Some(&archive()),
                Some(&approval),
            ),
            "reader_credential_unresolved",
        );
    }
    #[test]
    fn generation_refuses_unsupported_inputs() {
        type Change = fn(&mut Spec);
        let cases: [(Change, &str); 14] = [
            (|s| s.generation = 0, "reader_profile_invalid"),
            (
                |s| s.archive.control_projection = None,
                "reader_projection_unbound",
            ),
            (
                |s| s.identity.resource_id = writer_app(),
                "reader_profile_invalid",
            ),
            (
                |s| s.identity.client_id = READER_CLIENT.to_ascii_uppercase(),
                "reader_profile_invalid",
            ),
            (
                |s| s.identity = s.archive.writer_identities[0].clone(),
                "reader_identity_shared",
            ),
            (
                |s| s.identity.client_id = WRITER_CLIENT.into(),
                "reader_identity_shared",
            ),
            (
                |s| s.archive.writer_identities.clear(),
                "reader_identity_unanchored",
            ),
            (
                |s| s.archive.writer_identities[0].resource_id = String::new(),
                "reader_identity_unanchored",
            ),
            (
                |s| s.image = "contoso.azurecr.io/vlite:latest".into(),
                "reader_role_unsafe",
            ),
            (
                |s| s.token_secret_ref = "Reader-Token".into(),
                "reader_credential_unresolved",
            ),
            (
                |s| s.token_secret_ref = "verify-g7".into(),
                "reader_role_unsafe",
            ),
            (
                |s| s.token_secret_ref = "archive-target-g7".into(),
                "reader_role_unsafe",
            ),
            (|s| s.min_replicas = 0, "reader_scaling_invalid"),
            (|s| s.max_replicas = 0, "reader_scaling_invalid"),
        ];
        for (at, (change, code)) in cases.iter().enumerate() {
            let mut input = spec(7);
            change(&mut input);
            let error = generate(&input)
                .err()
                .unwrap_or_else(|| panic!("case {at}"));
            assert_eq!(error.code, *code, "case {at}: {}", error.message);
        }
    }

    /// Anything differing from the generated, approved pair stays refused:
    /// the evidence, the environment's identity, inline secrets, writer or
    /// external storage, extra mounts and mixed generations.
    #[test]
    fn a_generated_profile_fails_closed_on_every_mismatch() {
        let generated = generate(&spec(7)).unwrap();
        let case = generated_case(&generated);
        let run = |approval: Approval| {
            resolve(
                &case.loaded(),
                &case.writers,
                Some(&archive()),
                Some(&approval),
            )
        };
        // Approved for another generation's delivery.
        let g6: Value = serde_json::from_slice(&generate(&spec(6)).unwrap().profile).unwrap();
        refused(
            run(Approval {
                delivery: approved_delivery_for_test(&g6),
                ..case.approval()
            }),
            "reader_delivery_unapproved",
        );
        refused(
            run(Approval {
                environment_id: format!("{SUB}/managedEnvironments/other"),
                ..case.approval()
            }),
            "reader_profile_unapproved",
        );
        refused(
            run(Approval {
                token_secret_ref: "other-token".into(),
                ..case.approval()
            }),
            "reader_profile_unapproved",
        );
        refused(
            resolve(&case.loaded(), &case.writers, None, Some(&case.approval())),
            "reader_archive_unavailable",
        );
        // Generated for another tenant's archive.
        let foreign = generate(&Spec {
            archive: Archive {
                prefix: "tenants/t2/".into(),
                ..archive()
            },
            ..spec(7)
        })
        .unwrap();
        refused(generated_case(&foreign).run(), "reader_archive_mismatch");

        type Edit = fn(&mut Value);
        let cases: [(Edit, &str); 13] = [
            (
                |d| {
                    generated_body(d)["identity"]["userAssignedIdentities"] =
                        json!({WRITER_MI.replace("t1-writer", "t1-other"): {}})
                },
                "reader_profile_unapproved",
            ),
            (
                |d| generated_body(d)["identity"]["userAssignedIdentities"][WRITER_MI] = json!({}),
                "reader_profile_invalid",
            ),
            (
                |d| generated_body(d)["identity"]["type"] = json!("SystemAssigned, UserAssigned"),
                "reader_profile_invalid",
            ),
            (
                |d| {
                    generated_body(d)
                        .as_object_mut()
                        .unwrap()
                        .remove("identity");
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    generated_body(d)["properties"]["managedEnvironmentId"] =
                        json!(format!("{SUB}/managedEnvironments/other"))
                },
                "reader_input_binding_mismatch",
            ),
            (
                |d| {
                    generated_body(d)["properties"]
                        .as_object_mut()
                        .unwrap()
                        .remove("managedEnvironmentId");
                },
                "reader_input_binding_mismatch",
            ),
            (
                |d| generated_body(d)["properties"]["environmentId"] = json!(env_id()),
                "reader_input_binding_mismatch",
            ),
            (
                |d| {
                    generated_body(d)["properties"]["configuration"]["secrets"] =
                        json!([{"name": TOKEN_REF, "value": SENTINEL}])
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    generated_body(d)["properties"]["template"]["volumes"][1] = json!({
                        "name": "vlite-data", "storageType": "AzureFile", "storageName": "t1-writer-share"
                    })
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    generated_body(d)["properties"]["template"]["volumes"][0]["secrets"][2]["secretRef"] =
                        json!("control-target-g6")
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    let template = &mut generated_body(d)["properties"]["template"];
                    template["volumes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"name": "extra", "storageType": "EmptyDir"}));
                    template["containers"][0]["volumeMounts"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"volumeName": "extra", "mountPath": "/data/extra"}));
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    generated_body(d)["properties"]["template"]["containers"][0]["volumeMounts"]
                        [1]["mountPath"] = json!("/run/vlite/data")
                },
                "reader_profile_invalid",
            ),
            (
                |d| {
                    let files = d["files"].as_array_mut().unwrap();
                    let copy = files[0].clone();
                    files.push(copy);
                },
                "reader_profile_invalid",
            ),
        ];
        for (at, (edit, code)) in cases.iter().enumerate() {
            let error = generated_with(edit)
                .err()
                .unwrap_or_else(|| panic!("case {at}"));
            assert_eq!(error.code, *code, "case {at}: {}", error.message);
            assert!(!error.message.contains(SENTINEL));
        }
    }
}
