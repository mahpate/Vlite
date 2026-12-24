//! design-tenant-provisioning EPIC-004 ITEM-009/011: Azure Container Apps
//! effects behind a mockable ARM port, journaled by the ITEM-003 contract.
//!
//! [`Arm`] is the port. ITEM-020's [`super::arm::ArmClient`] implements it,
//! and the worker ([`super::worker::production_arm`]) builds one only after
//! every gate passes. Production cannot pass preflight yet, so no cloud
//! action can be dispatched (OD-002: no platform proof that a former
//! actuator stopped; OD-006: no qualification, quota or budget proof). Every effect goes
//! through one [`Driver`], which claims the operation first: without an
//! `ActuatorStopped` proof a second attempt is refused before the port is
//! called. The driver holds the fence generation it claimed and every
//! journal mutation names it, so once another attempt takes over, this
//! driver's next record (and so dispatch) is refused `actuator_fence_stale`.
//!
//! - ITEM-009: an operation-owned resource is created with a create-only
//!   PUT (the port contract: `If-None-Match: *`), recorded before dispatch,
//!   its cloud operation ID persisted as soon as it is returned, polled a
//!   bounded number of times and settled only from an exact readback
//!   (owner tag, configuration, provisioning state and, for an app, a
//!   complete revision inventory with exactly one active revision). A
//!   resume polls the persisted operation and reads back; it never
//!   dispatches again. A resource that exists before its first dispatch is
//!   refused, never adopted (so neither is the singleton); a prerequisite
//!   the profile names as pre-existing is only read and verified.
//! - ITEM-011: [`Profile::resolve`] reads a create operation's retained
//!   writer profile under the strict EPIC-008 schema (no other operation
//!   kind has one: `profile_unsupported`); [`preflight`] then needs
//!   qualification, quota and budget proofs that no production code can
//!   produce yet (OD-006), so it refuses; [`Driver::cleanup`] deletes,
//!   after a cancel, only apps this operation created; [`Driver::retire`]
//!   removes the verified route, stops the apps and seals `retired`. Data,
//!   archive and every pre-existing or non-app resource are always
//!   retained.
//! - EPIC-005 ITEM-012/013 (offline): [`Driver::reserve_readers`] anchors a
//!   reader change on the tenant's latest sealed receipt and plans the
//!   route it will publish; [`Driver::set_readers`] creates or updates the
//!   one private reader app, requires an eligible observed fleet (the
//!   writer authority's head, lineage, epoch, binding and staleness bound;
//!   unique replicas within the desired bounds) before it republishes the
//!   route with the reader endpoint, and removes a reader by unpublishing
//!   the endpoint before stopping the app. The route stays writer-only and
//!   the writer is never touched. [`Profile::reader`] is the offline reader
//!   profile contract: no environment storage, and no volume or mount but
//!   the owned app's exact reader layout of the delivery slice
//!   ([`reader_delivery`]: one replica-local EmptyDir and one generation of
//!   existing ACA secret file projections), so a reader never mounts writer
//!   (or any shared) storage; readback refuses any other live or
//!   active-revision storage ([`storage_drift`]). Only a named, bound
//!   encrypted reader create can use the worker's private credential
//!   source, after enrollment and the other gates. Every proof (pin scope,
//!   observation) can be collected offline only from independent authenticated
//!   sources ([`evidence`]); none has a production provider. Stop proofs remain
//!   test-only: production refuses (ITEM-008, OD-002, OD-005).
use super::guard::{self, Guards};
use super::*;
use crate::server::cloud_backup::{Pin, PinKind, Sets};
use crate::server::unique_json::UniqueJson;
use std::time::Duration;

pub(super) mod evidence;
pub(super) mod isolation;
pub(super) mod preflight_evidence;

/// Owner tag value prefix on every resource this contract creates.
pub(super) const OWNER_TAG: &str = "vlite-tenant";
/// Journal action names.
pub(super) const CREATE: &str = "create";
pub(super) const CREATE_APP: &str = "create-app";

/// A journal action that creates its resource (once per name per operation).
pub(super) fn is_create(operation: &str) -> bool {
    operation == CREATE || operation == CREATE_APP
}
const VERIFY: &str = "verify";
const DELETE_APP: &str = "delete-app";
const STOP_APP: &str = "stop-app";
/// EPIC-005 journal actions: an in-place reader update, the observed
/// fleet's eligibility (a read; `fleet/<app>`) and a control-owned release
/// of a stopped replica's pin (`pin/<set>/<pin>`).
const UPDATE_APP: &str = "update-app";
const ELIGIBLE: &str = "eligible";
const RELEASE_PIN: &str = "release-pin";
/// Reader plan tokens (EPIC-005), after the anchor and its route.
const TARGET: &str = "target=";
const ENDPOINT: &str = "endpoint=";
const READER: &str = "reader=";
const NO_ENDPOINT: &str = "-";
/// The retirement plan step (ITEM-011).
const PLAN: &str = "control/receipt";
/// Journal resource for the retirement's lifecycle guard hold/release.
const GUARD: &str = "control/guard";
const HOLD: &str = "hold";
const RELEASE: &str = "release";
/// A hold step's durable binding: the one guard version its writes may
/// replace (absence, or `GUARD_VERSION` + etag), or the cancellation's
/// fence, after which no hold write may be issued.
const GUARD_ABSENT: &str = "guard:absent";
const GUARD_VERSION: &str = "guard:version:";
const GUARD_FENCED: &str = "guard:fenced";

// ------------------------------------------------------------------ port

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Verb {
    /// Create-only: the port must refuse to overwrite an existing resource.
    Put {
        config_digest: String,
    },
    Delete,
    /// Deactivate every revision; the app and its storage remain.
    Stop,
    /// Roll an existing app to a new configuration (one new active
    /// revision); the port must refuse a missing app.
    Update {
        config_digest: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Call {
    pub(super) resource: String,
    /// The owner tag a `Put` sets.
    pub(super) owner: String,
    pub(super) verb: Verb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Poll {
    Running,
    Succeeded,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ArmError {
    /// A reader pre-send check refused locally; nothing was sent. Carries
    /// the sanitized refusal the spent step settles with.
    ReaderCheck(ApiError),
    /// The platform refused the request; it took no effect.
    Refused(String),
    /// Whether the request took effect is unknown.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Revision {
    pub(super) name: String,
    pub(super) active: bool,
    pub(super) config_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Revisions {
    /// Not an app.
    NotApplicable,
    /// Every revision, active or not.
    Complete(Vec<Revision>),
    /// Paged or partial: never proof.
    Incomplete,
}

/// One resource as the platform reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Observed {
    pub(super) owner: Option<String>,
    pub(super) config_digest: String,
    pub(super) succeeded: bool,
    pub(super) revisions: Revisions,
    /// EPIC-005 ITEM-012: the live resource or one of its active revisions
    /// declares `volumes` or `volumeMounts` (any depth or letter case) other
    /// than exactly its desired body's ([`storage_drift`]; any at all for an
    /// unmapped resource). `config_digest` compares only what the profile
    /// states, so it cannot see a volume added out of band; a reader
    /// operation refuses on this. ha-reader-identity-contract: also set
    /// when the live resource declares a managed identity other than the one
    /// its desired body states ([`identity_drift`]).
    pub(super) mounts: bool,
}

/// The ARM effects port. [`super::arm::ArmClient`] implements it; the worker
/// builds one only past every gate (OD-002, OD-006,
/// [`super::worker::production_arm`]).
pub(super) trait Arm {
    /// Whether this adapter may dispatch a new create ([`Verb::Put`] for a
    /// resource with no journaled step). Every adapter must declare it; there
    /// is no default. An adapter that cannot (as [`super::arm::ArmClient`])
    /// returns false: the worker then refuses before claiming an operation
    /// with no step, and [`Driver`] refuses a resource's new create before
    /// its pre-read, record or dispatch. Journaled creates (persisted
    /// handles) are resumed either way, and [`Arm::begin`] still refuses
    /// whatever the adapter cannot do.
    fn dispatches_new_creates(&self) -> bool;
    /// Whether this adapter may dispatch a new update ([`Verb::Update`]
    /// with no journaled step for its action). Every adapter must declare
    /// it; there is no default. It requires a server-enforced conditional
    /// update (an If-Match/ETag fence binding the owner check to the
    /// write): without one, a replacement between the pre-read and the PUT
    /// is overwritten and tagged ours, and readback cannot tell. An adapter
    /// that lacks it (as [`super::arm::ArmClient`]) returns false: the
    /// reader worker then refuses a pristine update change before its claim,
    /// and [`Driver`] refuses a new update before its pre-read, withdrawal,
    /// record or dispatch. Journaled updates (persisted handles, uncertain
    /// steps) are resumed either way.
    fn dispatches_new_updates(&self) -> bool;
    /// Whether this adapter may dispatch a new delete ([`Verb::Delete`]
    /// with no journaled step for its action). Every adapter must declare
    /// it; there is no default. It requires a server-enforced ownership
    /// fence binding the owner check to the DELETE: without one, a
    /// replacement between the owner-check read and the DELETE is deleted.
    /// An adapter that lacks it (as [`super::arm::ArmClient`]) returns
    /// false: [`Driver`] then refuses a needed new delete
    /// (`delete_fence_unproven`) before recording it. An absent resource
    /// still settles by readback, and journaled deletes (persisted
    /// handles, uncertain steps) are resumed either way, never redispatched.
    fn dispatches_new_deletes(&self) -> bool;
    /// Whether this adapter may dispatch a new stop ([`Verb::Stop`] with
    /// no journaled step for its action). Every adapter must declare it;
    /// there is no default. As for a delete, it requires a server-enforced
    /// ownership fence binding the owner check to the revision
    /// deactivations. An adapter that lacks it (as
    /// [`super::arm::ArmClient`]) returns false: [`Driver`] then refuses a
    /// needed new stop (`stop_fence_unproven`) before the route removal or
    /// unpublish that precedes it and before recording it. An absent or
    /// already-stopped app still settles by readback when no step was ever
    /// recorded for it, and journaled stops are resumed either way.
    fn dispatches_new_stops(&self) -> bool;
    /// Stage the values of a reader app's referenced secrets for its next
    /// create: `secrets` (the resolved projections) plus the tenant's reader
    /// token under `token_ref`. Called before the reader worker claims
    /// anything, so a refusal records nothing. Adapters that never send
    /// secret values (fakes) accept and ignore it; one that sends them
    /// ([`super::arm::ArmClient`]) refuses unless the set is exactly the
    /// body's declared one and its token source is custody-backed, and
    /// unless the body declares exactly `identity`. Encrypted readers
    /// check the live identity mapping and recheck the operation before
    /// opening custody.
    fn stage_reader_secrets<'a>(
        &self,
        _app: &str,
        _tenant: &str,
        _token_ref: &str,
        _secrets: &[super::reader_inputs::SecretFile],
        _identity: &super::reader_inputs::Identity,
        _recheck: &dyn Fn() -> Result<
            Option<super::reader_inputs::CredentialEnrollment<'a>>,
            ApiError,
        >,
    ) -> Result<(), ApiError> {
        Ok(())
    }
    /// Starts `call`. `Ok` is a handle [`Arm::poll`] can watch; it may name
    /// an effect the platform never accepted (an outcome unknown when the
    /// request was sent), whose poll then never reports `Succeeded` on its
    /// own. `Err(Refused)` means the call took no effect; `Err(Unknown)`
    /// means whether it did is unknown and there is nothing to poll.
    fn begin(&self, call: &Call) -> Result<String, ArmError>;
    /// Check locally just before sending. Adapters that block in preparation
    /// (e.g. to refresh a token) must repeat the check after that work.
    fn begin_checked(
        &self,
        call: &Call,
        check: &dyn Fn() -> Result<(), ArmError>,
    ) -> Result<String, ArmError> {
        check()?;
        self.begin(call)
    }
    /// One status check of `operation`. [`Driver`] polls a bounded number
    /// of times without sleeping, so an implementation paces itself
    /// (including any throttling back-off) before it answers.
    fn poll(&self, operation: &str) -> Result<Poll, ArmError>;
    /// The resource, or None when it does not exist.
    fn read(&self, resource: &str) -> Result<Option<Observed>, ArmError>;

    /// Only a readback of the owned app and its verified environment
    /// can confirm a platform-issued internal HTTPS origin.
    fn reader_origin(&self, _app: &str, _owner: &str) -> Option<String> {
        None
    }
}

// --------------------------------------------------------------- profile

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Ownership {
    /// Created and owned by the operation.
    Owned,
    /// Named by the profile as pre-existing: read and verified only.
    Verified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Desired {
    pub(super) resource: String,
    pub(super) config_digest: String,
    pub(super) app: bool,
    pub(super) ownership: Ownership,
}

/// Peak demand, including revision overlap during a rollout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Demand {
    pub(super) apps: u32,
    pub(super) cores_milli: u64,
    pub(super) memory_mib: u64,
}

/// EPIC-008: the approved writer deployment profile, the content a create
/// operation retains as its `writer_profile`:
/// `{"resources":[{"id":…,"ownership":"owned"|"verified","body":{…}}]}`
/// with optional `seed_configuration` containing explicit `dimensions` and
/// `encryption` (`{"mode":"none"}` or
/// `{"mode":"secret_reference","secretRef":"<version>"}`). `id` is a strict `Microsoft.App`
/// resource ID ([`resource_id::parse`]). An `owned` resource is a container
/// app (never the live singleton) the operation creates with `body` as its
/// ARM PUT body; a `verified` one already exists and is only read back
/// against `body`, the subset it must match. No body carries secret
/// material (secrets are separate secret-version references) or the owner
/// tag (the adapter adds it), and every app runs a single revision.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    resources: Vec<Entry>,
    #[serde(default, deserialize_with = "present_seed_configuration")]
    seed_configuration: Option<SeedConfiguration>,
}

fn present_seed_configuration<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SeedConfiguration>, D::Error> {
    SeedConfiguration::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedConfiguration {
    dimensions: usize,
    encryption: SeedEncryption,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum SeedEncryption {
    None {},
    SecretReference {
        #[serde(rename = "secretRef")]
        secret_ref: String,
    },
}

impl SeedConfiguration {
    fn encryption(&self) -> seed::Encryption {
        match &self.encryption {
            SeedEncryption::None {} => seed::Encryption::None,
            SeedEncryption::SecretReference { secret_ref } => {
                seed::Encryption::SecretReference(secret_ref.clone())
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    ownership: Ownership,
    body: Value,
}

/// A deployment profile: its resources in order, their peak demand and
/// each resource's desired body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Profile {
    resources: Vec<Desired>,
    peak: Demand,
    bodies: BTreeMap<String, Value>,
    seed_configuration: Option<SeedConfiguration>,
}

/// Identifying a duplicate is not permission to execute its profile. Keep
/// historical plain retries independent of later profile screening rules.
pub(super) fn encrypted_retry(bytes: &[u8]) -> Result<bool, ApiError> {
    #[derive(Deserialize)]
    struct Header {
        #[serde(default, deserialize_with = "present_seed_configuration")]
        seed_configuration: Option<SeedConfiguration>,
    }
    let header: Header = serde_json::from_slice(bytes).map_err(|_| input_unavailable())?;
    Ok(matches!(
        header.seed_configuration.map(|c| c.encryption),
        Some(SeedEncryption::SecretReference { .. })
    ))
}

impl Profile {
    /// A create operation's retained writer profile, read under the strict
    /// [`Document`] schema; every refusal is a 422 that never echoes the
    /// profile. No other operation kind has an approved profile schema yet
    /// (OD-006). A resolved profile still provisions nothing without every
    /// [`preflight`] proof.
    pub(super) fn resolve(loaded: &Loaded) -> Result<Self, ApiError> {
        let Payload::Create {
            writer_profile,
            resources,
            ..
        } = &loaded.intent.payload
        else {
            return Err(conflict(
                "profile_unsupported",
                "no approved deployment profile schema exists for this operation kind yet (OD-006); nothing is provisioned",
            ));
        };
        // `load` verified every retained content, so it is present there.
        let bytes = loaded
            .contents
            .get(writer_profile)
            .ok_or_else(input_unavailable)?;
        if sha256_hex(bytes) != *writer_profile {
            return Err(input_unavailable());
        }
        let profile = Self::parse(bytes)?;
        profile.validate_inventory(resources)?;
        if profile.seed_configuration.is_some() {
            profile.seed_config(loaded)?;
            profile.seed_launch()?;
        }
        Ok(profile)
    }

    /// Validates a create's complete offline profile contract before any
    /// submitted content is retained.
    pub(super) fn validate_submission(
        payload: &Payload,
        operation_id: &str,
        profile_bytes: &[u8],
        initialization_bytes: &[u8],
    ) -> Result<Self, ApiError> {
        let Payload::Create {
            writer_profile,
            initialization,
            resources,
            secret_versions,
            ..
        } = payload
        else {
            return Err(conflict(
                "profile_unsupported",
                "no approved deployment profile schema exists for this operation kind yet (OD-006); nothing is provisioned",
            ));
        };
        if sha256_hex(profile_bytes) != *writer_profile
            || sha256_hex(initialization_bytes) != *initialization
        {
            return Err(input_unavailable());
        }
        let profile = Self::parse(profile_bytes)?;
        profile.validate_inventory(resources)?;
        if profile.seed_configuration.is_some() {
            profile.seed_config_from(secret_versions, initialization_bytes)?;
            profile.seed_launch()?;
            profile.seed_key_binding(operation_id)?;
        }
        Ok(profile)
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self, ApiError> {
        Self::build(writer_input(bytes)?)
    }

    /// The reader delivery slice: [`Self::parse`] for a reader profile. The
    /// writer screen ([`secret`]) runs on every body except the
    /// `properties.template.volumes` of one that declares exactly the reader
    /// layout ([`reader_delivery`]), whose secret projection list names
    /// existing ACA secrets by generation and carries no value. Any other
    /// declaration is refused here or by [`Self::reader`]. The retained
    /// value (and so every digest) is kept exactly as given.
    pub(super) fn parse_reader(bytes: &[u8]) -> Result<Self, ApiError> {
        let value = unique(bytes)?;
        let mut screened = value.clone();
        if let Some(entries) = screened.get_mut("resources").and_then(Value::as_array_mut) {
            for body in entries.iter_mut().filter_map(|entry| entry.get_mut("body")) {
                if reader_delivery(body)?.is_some() {
                    // `reader_delivery` proved this exact path is an object.
                    if let Some(template) = body
                        .pointer_mut("/properties/template")
                        .and_then(Value::as_object_mut)
                    {
                        template.remove("volumes");
                    }
                    // The template's non-secret projection-witness binding
                    // (exact names, string values); `reader_inputs` checks
                    // their values. Anything else still meets the screen.
                    if let Some(env) = body
                        .pointer_mut("/properties/template/containers/0/env")
                        .and_then(Value::as_array_mut)
                    {
                        env.retain(|entry| !projection_binding(entry));
                    }
                }
            }
        }
        if secret(&screened) {
            return Err(secret_material());
        }
        Self::build(value)
    }

    fn build(value: Value) -> Result<Self, ApiError> {
        let Ok(Document {
            resources: entries,
            seed_configuration,
        }) = serde_json::from_value(value)
        else {
            return Err(invalid(
                "writer profile does not match the deployment profile schema",
            ));
        };
        if let Some(config) = &seed_configuration {
            seed::SeedConfig::validate_choices(config.dimensions, &config.encryption())?;
        }
        if entries.is_empty() {
            return Err(invalid("writer profile names no resources"));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut peak = Demand {
            apps: 0,
            cores_milli: 0,
            memory_mib: 0,
        };
        let (mut resources, mut bodies) = (Vec::new(), BTreeMap::new());
        for Entry {
            id,
            ownership,
            body,
        } in entries
        {
            let Some((kind, name)) = resource_id::parse(&id) else {
                return Err(invalid("writer profile names an unsupported resource ID"));
            };
            // ARM compares the segments of a resource ID case-insensitively.
            if !names.insert(id.to_ascii_lowercase()) {
                return Err(invalid("writer profile names a resource twice"));
            }
            let app = kind == resource_id::Type::ContainerApp;
            let owned = ownership == Ownership::Owned;
            if owned && !app {
                return Err(invalid("the operation may own only container apps"));
            }
            if owned && resource_id::singleton(name) {
                return Err(invalid(
                    "the operation never owns a live singleton resource",
                ));
            }
            check_body(&body, app)?;
            if app {
                peak.apps = peak.apps.checked_add(1).ok_or_else(out_of_range)?;
            }
            if owned {
                let (cores_milli, memory_mib) = demand(&body)?;
                peak.cores_milli =
                    (peak.cores_milli.checked_add(cores_milli)).ok_or_else(out_of_range)?;
                peak.memory_mib =
                    (peak.memory_mib.checked_add(memory_mib)).ok_or_else(out_of_range)?;
            }
            resources.push(Desired {
                resource: id.clone(),
                config_digest: digest::config_digest(&body),
                app,
                ownership,
            });
            bodies.insert(id, body);
        }
        let profile = Self {
            resources,
            peak,
            bodies,
            seed_configuration,
        };
        if !profile.valid() {
            return Err(invalid("deployment profile is invalid"));
        }
        // Candidate C: the generated installer belongs only on the one
        // owned writer of an encrypted create, which `seed_launch` binds.
        let installers: Vec<&String> = profile
            .bodies
            .iter()
            .filter(|(_, body)| seed_install_operation(body).is_some())
            .map(|(id, _)| id)
            .collect();
        if !installers.is_empty() {
            let mut owned = profile
                .resources
                .iter()
                .filter(|d| d.ownership == Ownership::Owned);
            let writer = match (owned.next(), owned.next()) {
                (Some(writer), None) if writer.app => Some(&writer.resource),
                _ => None,
            };
            if profile.seed_key_version().is_none() || writer.is_none_or(|w| installers != [w]) {
                return Err(seed_launch_invalid());
            }
        }
        profile.validate_nfs_installer()?;
        Ok(profile)
    }

    /// NFS is an installer-only declaration, not a platform isolation proof.
    /// Destination-to-storage ARM identity is checked separately by the seed
    /// publication path.
    fn validate_nfs_installer(&self) -> Result<(), ApiError> {
        fn mentions_nfs(value: &Value) -> bool {
            match value {
                Value::Object(map) => map.iter().any(|(key, value)| {
                    key.eq_ignore_ascii_case("nfsAzureFile")
                        || (key.eq_ignore_ascii_case("storageType")
                            && value
                                .as_str()
                                .is_some_and(|s| s.trim().to_ascii_lowercase().starts_with("nfs")))
                        || mentions_nfs(value)
                }),
                Value::Array(values) => values.iter().any(mentions_nfs),
                _ => false,
            }
        }
        if !self.bodies.values().any(mentions_nfs) {
            return Ok(());
        }
        let invalid_nfs =
            || invalid("NFS storage requires the exact encrypted seed installer profile");
        let mut owned = self
            .resources
            .iter()
            .filter(|r| r.ownership == Ownership::Owned);
        let writer = match (owned.next(), owned.next()) {
            (Some(writer), None) if writer.app && self.seed_key_version().is_some() => writer,
            _ => return Err(invalid_nfs()),
        };
        let body = &self.bodies[&writer.resource];
        seed_install_operation(body).ok_or_else(invalid_nfs)?;
        let template = at(body, &["properties", "template"])?.ok_or_else(invalid_nfs)?;
        let screened = without_seed_install_volume(body);
        let volumes = at(&screened, &["properties", "template", "volumes"])?
            .and_then(Value::as_array)
            .ok_or_else(invalid_nfs)?;
        let [data] = volumes.as_slice() else {
            return Err(invalid_nfs());
        };
        let component = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
                && s.bytes().last().is_some_and(|b| b.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        let volume_name = at(data, &["name"])?
            .and_then(Value::as_str)
            .filter(|s| component(s))
            .ok_or_else(invalid_nfs)?;
        let storage_name = at(data, &["storageName"])?
            .and_then(Value::as_str)
            .filter(|s| component(s))
            .ok_or_else(invalid_nfs)?;
        if data
            != &serde_json::json!({"name": volume_name, "storageType": "NfsAzureFile", "storageName": storage_name})
        {
            return Err(invalid_nfs());
        }
        let main = at(template, &["containers"])?
            .and_then(Value::as_array)
            .and_then(|v| v.first())
            .ok_or_else(invalid_nfs)?;
        let expected_mounts = serde_json::json!([
            {"volumeName": volume_name, "mountPath": "/data"},
            seed_token_mount(), seed_runtime_mount()
        ]);
        if at(main, &["volumeMounts"])? != Some(&expected_mounts) {
            return Err(invalid_nfs());
        }
        let mut screened = screened;
        screened["properties"]["template"]["volumes"] = Value::Null;
        if mentions_nfs(&screened) {
            return Err(invalid_nfs());
        }
        let declarations = declarations(body);
        if declarations.len() != 3
            || !declarations.contains_key("/properties/template/volumes")
            || !declarations.contains_key("/properties/template/containers/0/volumeMounts")
            || !declarations.contains_key("/properties/template/initContainers/0/volumeMounts")
        {
            return Err(invalid_nfs());
        }
        let storages: Vec<_> = self
            .resources
            .iter()
            .filter(|r| {
                matches!(
                    resource_id::parse(&r.resource),
                    Some((resource_id::Type::Storage, _))
                )
            })
            .collect();
        let [storage] = storages.as_slice() else {
            return Err(invalid_nfs());
        };
        if storage.ownership != Ownership::Verified {
            return Err(invalid_nfs());
        }
        let storage_body = &self.bodies[&storage.resource];
        if at(storage_body, &["properties", "nfsAzureFile"])?.is_none()
            || seed::storage::file_share(storage_body).is_none()
            || self.bodies.iter().any(|(id, body)| {
                id != &writer.resource && id != &storage.resource && mentions_nfs(body)
            })
        {
            return Err(invalid_nfs());
        }
        Ok(())
    }

    /// Each resource's desired body by ID; the ARM adapter is built from it.
    pub(super) fn bodies(&self) -> &BTreeMap<String, Value> {
        &self.bodies
    }

    /// Refuses (`create_name_unbound`) unless every app this operation owns
    /// is named [`bound_app_name`] of `operation_id`: the precondition for an
    /// adapter that dispatches new creates
    /// ([`super::arm::ArmClient::with_bound_creates`]).
    pub(super) fn require_bound_creates(&self, operation_id: &str) -> Result<(), ApiError> {
        let unbound = self.resources.iter().any(|desired| {
            desired.ownership == Ownership::Owned
                && !resource_id::parse(&desired.resource)
                    .is_some_and(|(_, name)| is_bound_app_name(operation_id, name))
        });
        if unbound {
            return Err(conflict(
                "create_name_unbound",
                "an owned app is not named for this operation; no create was recorded",
            ));
        }
        Ok(())
    }

    /// EPIC-005 ITEM-012 (offline contract): the one container app a
    /// reader profile owns. Otherwise the profile may only verify container
    /// apps and managed environments: it names no environment storage, and
    /// no body but the owned app's declares `volumes` or `volumeMounts`
    /// (anywhere, in any letter case). The owned app declares either none or
    /// exactly the reader layout of the delivery slice ([`reader_delivery`]:
    /// one replica-local EmptyDir and one generation of existing ACA secret
    /// file projections), so a reader never mounts writer (or any shared)
    /// storage. A declaration is not qualified isolation and proves nothing
    /// about the secrets' contents. Isolation is never inferred from a name.
    /// This only adds refusals: a reader profile still needs every
    /// [`preflight`] proof, and [`Profile::resolve`] still refuses reader
    /// operations (`profile_unsupported`).
    pub(super) fn reader(&self) -> Result<&Desired, ApiError> {
        if self.seed_configuration.is_some() {
            return Err(reader_invalid(
                "a reader profile must not specify seed configuration",
            ));
        }
        for desired in &self.resources {
            match resource_id::parse(&desired.resource) {
                Some((
                    resource_id::Type::ContainerApp | resource_id::Type::ManagedEnvironment,
                    _,
                )) => {}
                Some((resource_id::Type::Storage, _)) => {
                    return Err(reader_invalid(
                        "a reader profile must not name environment storage",
                    ));
                }
                None => {
                    return Err(reader_invalid(
                        "a reader profile names an unsupported resource ID",
                    ));
                }
            }
        }
        let mut owned = self
            .resources
            .iter()
            .filter(|d| d.ownership == Ownership::Owned);
        let reader = match (owned.next(), owned.next()) {
            (Some(reader), None) if reader.app => reader,
            _ => return Err(reader_invalid("a reader profile owns exactly one app")),
        };
        for (id, body) in &self.bodies {
            if id == &reader.resource {
                reader_delivery(body)?;
            } else if mounts(body) {
                return Err(reader_invalid(DELIVERY));
            }
        }
        Ok(reader)
    }

    fn reader_for(&self, min: u32, max: u32) -> Result<&Desired, ApiError> {
        let reader = self.reader()?;
        // Driver history tests can use synthetic ARM digests without a body.
        // Real profiles always carry the canonical ARM body for each resource.
        #[cfg(test)]
        if self.bodies.is_empty() {
            return Ok(reader);
        }
        let mismatch = || reader_invalid("reader profile replica bounds do not match the intent");
        let body = self.bodies.get(&reader.resource).ok_or_else(mismatch)?;
        for (field, expected) in [("minReplicas", min), ("maxReplicas", max)] {
            let actual = at(body, &["properties", "template", "scale", field])
                .map_err(|_| mismatch())?
                .and_then(Value::as_u64);
            if actual != Some(u64::from(expected)) {
                return Err(mismatch());
            }
        }
        Ok(reader)
    }

    fn seed_config(&self, loaded: &Loaded) -> Result<seed::SeedConfig, ApiError> {
        let Payload::Create {
            initialization,
            secret_versions,
            ..
        } = &loaded.intent.payload
        else {
            return Err(invalid("seed configuration requires a create intent"));
        };
        let manifest = loaded
            .contents
            .get(initialization)
            .filter(|bytes| sha256_hex(bytes) == *initialization)
            .ok_or_else(input_unavailable)?;
        let config = self.seed_config_from(secret_versions, manifest)?;
        self.seed_key_binding(&loaded.intent.operation_id)?;
        Ok(config)
    }

    /// Intent binding only: this neither resolves a key nor proves its origin,
    /// existence, immutability or ACL. The app namespace is also intent-bound.
    fn seed_key_binding(&self, operation_id: &str) -> Result<(), ApiError> {
        if let Some(reference) = self.seed_key_version()
            && reference != seed_key_reference(operation_id)?
        {
            return Err(seed::unsupported(
                "seed key reference is not bound to this create operation",
            ));
        }
        Ok(())
    }

    pub(super) fn seed_key_version(&self) -> Option<&str> {
        match &self.seed_configuration.as_ref()?.encryption {
            SeedEncryption::SecretReference { secret_ref } => Some(secret_ref),
            SeedEncryption::None {} => None,
        }
    }

    pub(super) fn installer_body(&self, operation: &str) -> Option<&Value> {
        self.seed_key_version()?;
        let writer = self
            .resources
            .iter()
            .find(|r| r.app && r.ownership == Ownership::Owned)?;
        self.bodies
            .get(&writer.resource)
            .filter(|body| seed_install_operation(body).as_deref() == Some(operation))
    }

    fn seed_launch(&self) -> Result<(), ApiError> {
        let Some(SeedConfiguration {
            encryption: SeedEncryption::SecretReference { secret_ref },
            ..
        }) = &self.seed_configuration
        else {
            return Ok(());
        };
        let mut owned = self
            .resources
            .iter()
            .filter(|d| d.ownership == Ownership::Owned);
        let writer = match (owned.next(), owned.next()) {
            (Some(writer), None) if writer.app => writer,
            _ => return Err(invalid("a seeded profile owns exactly one writer app")),
        };
        let body = &self.bodies[&writer.resource];
        let template = at(body, &["properties", "template"])?.ok_or_else(seed_launch_invalid)?;
        // Candidate C: the only init container a seeded writer may declare
        // is exactly the product-generated seed installer of this create.
        let installer = at(template, &["initContainers"])?.is_some();
        if installer
            && seed_install_operation(body).as_deref()
                != Some(secret_ref.split_once('@').map_or("", |(_, op)| op))
        {
            return Err(seed_launch_invalid());
        }
        let containers = at(template, &["containers"])?
            .and_then(Value::as_array)
            .filter(|items| items.len() == 1)
            .ok_or_else(seed_launch_invalid)?;
        let container = &containers[0];
        if at(container, &["name"])?.and_then(Value::as_str) != Some("vlite") {
            return Err(seed_launch_invalid());
        }
        if let Some(mounts) = at(container, &["volumeMounts"])? {
            let mounts = mounts.as_array().ok_or_else(seed_launch_invalid)?;
            let mut paths = std::collections::BTreeSet::new();
            for mount in mounts {
                let path = at(mount, &["mountPath"])?
                    .and_then(Value::as_str)
                    .ok_or_else(seed_launch_invalid)?;
                // Only the installer's writer has the generated startup
                // token mount, which `seed_install_operation` pins exactly.
                let token = installer && *mount == seed_token_mount();
                if mount.as_object().map(|m| m.len()) != Some(2)
                    || !(matches!(path, "/data" | "/run/vlite") || token)
                    || !paths.insert(path)
                    || at(mount, &["volumeName"])?
                        .and_then(Value::as_str)
                        .is_none_or(|name| {
                            name.is_empty()
                                || name == SEED_INSTALL
                                || (installer && !token && name.eq_ignore_ascii_case(TOKEN_VOLUME))
                        })
                {
                    return Err(seed_launch_invalid());
                }
            }
        }
        let image = at(container, &["image"])?
            .and_then(Value::as_str)
            .ok_or_else(seed_launch_invalid)?;
        if !image.split_once("@sha256:").is_some_and(|(repo, hash)| {
            !repo.is_empty()
                && !repo.chars().any(|c| c.is_whitespace() || c.is_control())
                && is_hex(hash, 64)
        }) || at(container, &["command"])?
            != Some(&serde_json::json!(["/usr/local/bin/vlite-server"]))
        {
            return Err(seed_launch_invalid());
        }
        // An exhaustive argv grammar excludes create flags, key-file overrides,
        // shell evaluation and image-default CMD, not just a literal flag scan.
        // A generated installer's writer reads its one startup token from
        // its generated projection (W-AUTH); a key-only launch is unchanged.
        let args = at(container, &["args"])?
            .and_then(Value::as_array)
            .ok_or_else(seed_launch_invalid)?;
        let pinned = seed_launch_args(installer);
        let launch =
            if installer && args.last().and_then(Value::as_str) == Some("--archive-before-ack") {
                &args[..args.len() - 1]
            } else {
                args.as_slice()
            };
        if Some(launch) != pinned.as_array().map(Vec::as_slice) {
            return Err(seed_launch_invalid());
        }
        let env = match at(container, &["env"])? {
            None => &[][..],
            Some(Value::Array(entries)) => entries,
            Some(_) => return Err(seed_launch_invalid()),
        };
        let mut names = std::collections::BTreeSet::new();
        let mut key = None;
        for entry in env {
            let name = at(entry, &["name"])?
                .and_then(Value::as_str)
                .ok_or_else(seed_launch_invalid)?;
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(seed_launch_invalid());
            }
            match name {
                "VLITE_ENCRYPTION_KEY_HEX" => {
                    if entry.as_object().map(|e| e.len()) != Some(2) {
                        return Err(seed_launch_invalid());
                    }
                    key = Some(
                        at(entry, &["secretRef"])?
                            .and_then(Value::as_str)
                            .ok_or_else(seed_launch_invalid)?,
                    );
                }
                "RUST_LOG" | "VLITE_SLOW_QUERY_MS" => {
                    if entry.as_object().map(|e| e.len()) != Some(2)
                        || at(entry, &["value"])?.and_then(Value::as_str).is_none()
                    {
                        return Err(seed_launch_invalid());
                    }
                }
                "VLITE_AUTH_TOKEN" => {
                    // An installer's writer has its one token source already.
                    if installer
                        || entry.as_object().map(|e| e.len()) != Some(2)
                        || !at(entry, &["secretRef"])?
                            .and_then(Value::as_str)
                            .is_some_and(secret_name)
                    {
                        return Err(seed_launch_invalid());
                    }
                }
                _ => return Err(seed_launch_invalid()),
            }
        }
        if key != Some(seed_key_name(secret_ref)?) {
            return Err(seed_launch_invalid());
        }
        // A credential must not reuse the database key reference.
        if env.iter().any(|e| {
            e.get("name").and_then(Value::as_str) != Some("VLITE_ENCRYPTION_KEY_HEX")
                && e.get("secretRef").and_then(Value::as_str) == key
        }) {
            return Err(seed_launch_invalid());
        }
        Ok(())
    }

    fn seed_config_from(
        &self,
        secret_versions: &[String],
        manifest: &[u8],
    ) -> Result<seed::SeedConfig, ApiError> {
        let config = self.seed_configuration.as_ref().ok_or_else(|| {
            seed::unsupported("writer profile does not specify a seed configuration")
        })?;
        let encryption = config.encryption();
        if let seed::Encryption::SecretReference(reference) = &encryption
            && secret_versions
                .iter()
                .filter(|item| *item == reference)
                .count()
                != 1
        {
            return Err(seed::unsupported(
                "seed encryption secret version must occur once in the create intent",
            ));
        }
        seed::SeedConfig::new(config.dimensions, encryption, manifest)
    }

    fn validate_inventory(&self, resources: &[String]) -> Result<(), ApiError> {
        let accepted: std::collections::BTreeSet<_> =
            resources.iter().map(|id| id.to_ascii_lowercase()).collect();
        let planned: std::collections::BTreeSet<_> = self
            .resources
            .iter()
            .map(|desired| desired.resource.to_ascii_lowercase())
            .collect();
        if accepted.len() != resources.len() || accepted != planned {
            return Err(conflict(
                "profile_resource_mismatch",
                "the writer profile does not match the accepted resource inventory",
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn for_test(resources: Vec<Desired>, peak: Demand) -> Self {
        Self {
            resources,
            peak,
            bodies: BTreeMap::new(),
            seed_configuration: None,
        }
    }

    pub(super) fn resources(&self) -> &[Desired] {
        &self.resources
    }

    #[cfg(test)]
    pub(super) fn peak(&self) -> Demand {
        self.peak
    }

    /// What a production preflight proof is bound to: every resource's ID,
    /// ownership and configuration digest in order, and the peak demand.
    fn binding(&self) -> String {
        let mut text = String::from("vlite.preflight-binding/1\n");
        for desired in &self.resources {
            text.push_str(&format!(
                "{}\0{:?}\0{}\0{}\n",
                desired.resource.to_ascii_lowercase(),
                desired.ownership,
                desired.app,
                desired.config_digest
            ));
        }
        let Demand {
            apps,
            cores_milli,
            memory_mib,
        } = self.peak;
        text.push_str(&format!("{apps}\0{cores_milli}\0{memory_mib}\n"));
        sha256_hex(text.as_bytes())
    }

    fn valid(&self) -> bool {
        let mut names = std::collections::BTreeSet::new();
        let apps = self.resources.iter().filter(|d| d.app).count();
        !self.resources.is_empty()
            && self.resources.iter().all(|d| {
                text(&d.resource)
                    && d.resource.len() <= 512
                    && !d.resource.contains(' ')
                    && !d.resource.contains('=')
                    && d.resource != PLAN
                    && is_hex(&d.config_digest, 64)
                    && names.insert(d.resource.as_str())
            })
            && u32::try_from(apps).is_ok_and(|apps| apps <= self.peak.apps)
    }
}

fn input_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "operation_input_unavailable",
        "retained operation content is missing or corrupt",
    )
}

pub(super) fn seed_config(loaded: &Loaded) -> Result<seed::SeedConfig, ApiError> {
    Profile::resolve(loaded)?.seed_config(loaded)
}

/// Generation one of a dedicated app-scoped secret. The operation ID is known
/// before submission and the immutable create intent binds it to its tenant.
/// The shortened name respects the existing conservative ACA name bound; it
/// is not a global exclusivity index or evidence about materialized contents.
pub(super) fn seed_key_reference(operation_id: &str) -> Result<String, ApiError> {
    if !is_hex(operation_id, 32) {
        return Err(seed::unsupported(
            "seed key binding requires a valid create intent",
        ));
    }
    let digest = sha256_hex(format!("vlite.seed-key/1\0{operation_id}").as_bytes());
    Ok(format!("s{}-g1@{operation_id}", &digest[..16]))
}

/// The longest label of an operation-bound app name ([`bound_app_name`]).
const BOUND_LABEL_MAX: usize = 15;

/// An operation-bound container app name: `{label}-{16 hex}`, the hex
/// a domain-separated digest of the operation ID and the label (at most 32
/// characters, a valid ACA name). The operation ID is known before
/// submission and the create intent binds it to its tenant, so only that
/// operation's single claimed attempt ever creates at this name (see
/// [`super::arm::ArmClient::with_bound_creates`]). It is no server-side
/// create-only primitive: anything already there is detected by the
/// pre-read, and a racing creator by provenance readback, never adopted.
pub(super) fn bound_app_name(operation_id: &str, label: &str) -> Option<String> {
    let bytes = label.as_bytes();
    let valid = is_hex(operation_id, 32)
        && (1..=BOUND_LABEL_MAX).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && !label.contains("--")
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if !valid {
        return None;
    }
    let digest = sha256_hex(format!("vlite.app-name/1\0{operation_id}\0{label}").as_bytes());
    Some(format!("{label}-{}", &digest[..16]))
}

/// Whether `name` is [`bound_app_name`] of `operation_id` for its own label
/// (compared exactly: ACA app names are lowercase).
pub(super) fn is_bound_app_name(operation_id: &str, name: &str) -> bool {
    name.rsplit_once('-')
        .and_then(|(label, _)| bound_app_name(operation_id, label))
        .is_some_and(|bound| bound == name)
}

fn seed_key_name(reference: &str) -> Result<&str, ApiError> {
    let (name, operation) = reference.split_once('@').ok_or_else(seed_launch_invalid)?;
    if !is_hex(operation, 32) || reference != seed_key_reference(operation)? {
        return Err(seed_launch_invalid());
    }
    Ok(name)
}

fn seed_launch_invalid() -> ApiError {
    invalid(
        "a seeded writer requires the pinned explicit server launch and its sole bound key input",
    )
}

/// Candidate C: the name of the product-generated seed installer init
/// container and of the Secret volume carrying its bundle.
pub(super) const SEED_INSTALL: &str = "seed-install";
/// Where the installer reads its bundle; never mounted by the writer.
pub(super) const SEED_BUNDLE_MOUNT: &str = "/run/vlite-seed";
pub(super) const SEED_BUNDLE_FILE: &str = "bundle.json";

/// The ACA secret carrying `operation_id`'s seed install bundle:
/// generation one, domain-separated from the key secret's name.
pub(super) fn seed_bundle_name(operation_id: &str) -> Option<String> {
    if !is_hex(operation_id, 32) {
        return None;
    }
    let digest = sha256_hex(format!("vlite.seed-bundle/1\0{operation_id}").as_bytes());
    Some(format!("b{}-g1", &digest[..16])).filter(|name| secret_name(name))
}

/// The exact bundle volume of `operation_id`'s installer.
pub(super) fn seed_install_volume(operation_id: &str) -> Option<Value> {
    Some(serde_json::json!({
        "name": SEED_INSTALL,
        "storageType": "Secret",
        "secrets": [{"secretRef": seed_bundle_name(operation_id)?, "path": SEED_BUNDLE_FILE}],
    }))
}

/// The file the startup token of a generated installer's writer is
/// projected as, under [`READER_TOKEN_MOUNT`] ([`READER_TOKEN_FILE`]).
const SEED_TOKEN_FILE: &str = "backend.token";

/// The ACA secret carrying the inert startup token (W-AUTH) of
/// `operation_id`'s installer-enabled writer: generation one,
/// domain-separated from the key's and the bundle's names. Key delivery
/// alone mints its value.
pub(super) fn seed_token_name(operation_id: &str) -> Option<String> {
    if !is_hex(operation_id, 32) {
        return None;
    }
    let digest = sha256_hex(format!("vlite.seed-token/1\0{operation_id}").as_bytes());
    Some(format!("t{}-g1", &digest[..16])).filter(|name| secret_name(name))
}

/// The exact startup token volume of `operation_id`'s installer-enabled
/// writer: [`seed_token_name`] alone, projected as [`READER_TOKEN_FILE`].
pub(super) fn seed_token_volume(operation_id: &str) -> Option<Value> {
    Some(serde_json::json!({
        "name": TOKEN_VOLUME,
        "storageType": "Secret",
        "secrets": [{"secretRef": seed_token_name(operation_id)?, "path": SEED_TOKEN_FILE}],
    }))
}

/// The writer main's one mount of [`seed_token_volume`].
pub(super) fn seed_token_mount() -> Value {
    serde_json::json!({"volumeName": TOKEN_VOLUME, "mountPath": READER_TOKEN_MOUNT})
}

const RUNTIME_VOLUME: &str = "vlite-runtime";

pub(super) fn seed_runtime_volume(operation: &str) -> Value {
    let secrets = super::seed::custody::runtime::layout(operation)
        .map(|(path, name)| serde_json::json!({"secretRef": name, "path": path}));
    serde_json::json!({"name": RUNTIME_VOLUME, "storageType": "Secret", "secrets": secrets})
}

pub(super) fn seed_runtime_mount() -> Value {
    serde_json::json!({"volumeName": RUNTIME_VOLUME, "mountPath": super::seed::custody::runtime::MOUNT})
}

/// The pinned seeded writer argv; with `token`, the generated installer's
/// writer additionally reads its one startup token through `--token-file`
/// (W-AUTH, as `New-VLiteHaAppTemplate` orders it).
pub(super) fn seed_launch_args(token: bool) -> Value {
    let mut args = vec![
        "/data/vectors.vlite",
        "--serve-mode",
        "writer",
        "--bind",
        "0.0.0.0:8080",
        "--allow-remote",
        "--gateway-trust-file",
        "/run/vlite/trust.json",
    ];
    if token {
        args.extend(["--token-file", READER_TOKEN_FILE]);
    }
    args.extend([
        "--durability",
        "full",
        "--authority-target-file",
        "/run/vlite/archive-target.json",
        "--archive-policy-file",
        "/run/vlite/archive-policy.json",
    ]);
    serde_json::json!(args)
}

/// The exact installer init container of `operation_id` for the writer
/// container `main`: the same digest-pinned image and resources, the fixed
/// `seed-install` verb, only the bound key secret, and only the writer's
/// own `/data` mount plus the bundle. `None` if `main` lacks a string
/// image, resources or exactly one `/data` mount.
pub(super) fn seed_install_init(operation_id: &str, main: &Value) -> Option<Value> {
    let image = main.get("image")?.as_str()?;
    let resources = main.get("resources")?;
    let mut data = main
        .get("volumeMounts")?
        .as_array()?
        .iter()
        .filter(|m| m.get("mountPath").and_then(Value::as_str) == Some("/data"));
    let data = match (data.next(), data.next()) {
        (Some(data), None) => data,
        _ => return None,
    };
    let reference = seed_key_reference(operation_id).ok()?;
    let key = reference.split_once('@')?.0;
    Some(serde_json::json!({
        "name": SEED_INSTALL,
        "image": image,
        "command": ["/usr/local/bin/vlite-server"],
        "args": ["tenant-deployment", "seed-install", "--operation", operation_id],
        "env": [{"name": "VLITE_ENCRYPTION_KEY_HEX", "secretRef": key}],
        "resources": resources,
        "volumeMounts": [data, {"volumeName": SEED_INSTALL, "mountPath": SEED_BUNDLE_MOUNT}],
    }))
}

/// The operation whose exact generated installer `body` declares: its one
/// init container equals [`seed_install_init`] of the body's one container,
/// its volumes hold exactly the generated bundle, token and runtime
/// projections. Only main mounts the token and runtime; only init mounts
/// the bundle. Any other declaration (a second
/// or foreign init, any changed field, a spelling in another letter case, a
/// launch without its token projection) is `None`.
pub(super) fn seed_install_operation(body: &Value) -> Option<String> {
    let template = body.get("properties")?.get("template")?.as_object()?;
    let only = |key: &str| {
        let mut spelled = template.keys().filter(|k| k.eq_ignore_ascii_case(key));
        matches!((spelled.next(), spelled.next()), (Some(k), None) if k == key)
    };
    if !only("initContainers") || !only("volumes") || !only("containers") {
        return None;
    }
    let [init] = template.get("initContainers")?.as_array()?.as_slice() else {
        return None;
    };
    let [main] = template.get("containers")?.as_array()?.as_slice() else {
        return None;
    };
    let operation = init.get("args")?.get(3)?.as_str()?;
    if *init != seed_install_init(operation, main)? {
        return None;
    }
    let generated = seed_install_volume(operation)?;
    let token = seed_token_volume(operation)?;
    let runtime = seed_runtime_volume(operation);
    let volumes = template.get("volumes")?.as_array()?;
    let once = |want: &Value| volumes.iter().filter(|v| *v == want).count() == 1;
    let rest: Vec<Value> = volumes
        .iter()
        .filter(|v| **v != generated && **v != token && **v != runtime)
        .cloned()
        .collect();
    let named = |v: &Value| {
        v.as_object().is_some_and(|v| {
            v.iter().any(|(k, n)| {
                k.eq_ignore_ascii_case("name")
                    && n.as_str().is_some_and(|n| {
                        n.eq_ignore_ascii_case(SEED_INSTALL)
                            || n.eq_ignore_ascii_case(TOKEN_VOLUME)
                            || n.eq_ignore_ascii_case(RUNTIME_VOLUME)
                    })
            })
        })
    };
    let mounts = main.get("volumeMounts").and_then(Value::as_array);
    let main_mounts_bundle = mounts.is_some_and(|m| m.iter().any(named_mount));
    let projected = |name: &str, mount: Value| {
        let Some(mounts) = mounts else { return false };
        let mut matching = mounts
            .iter()
            .filter(|m| names_volume(m, name) || m.get("mountPath") == Some(&mount["mountPath"]));
        matches!((matching.next(), matching.next()), (Some(only), None) if *only == mount)
    };
    (once(&generated)
        && once(&token)
        && once(&runtime)
        && volumes.len() == rest.len() + 3
        && !rest.iter().any(named)
        && !secret_volume(&serde_json::json!({ "volumes": rest }))
        && !main_mounts_bundle
        && projected(TOKEN_VOLUME, seed_token_mount())
        && projected(RUNTIME_VOLUME, seed_runtime_mount()))
    .then(|| operation.to_owned())
}

fn named_mount(mount: &Value) -> bool {
    names_volume(mount, SEED_INSTALL)
}

/// `mount` names volume `volume`, in any letter case.
fn names_volume(mount: &Value, volume: &str) -> bool {
    mount.as_object().is_some_and(|m| {
        m.iter().any(|(k, n)| {
            k.eq_ignore_ascii_case("volumeName")
                && n.as_str().is_some_and(|n| n.eq_ignore_ascii_case(volume))
        })
    })
}

/// `value` with the exact generated installer volumes (bundle, startup
/// token and runtime) of a body declaring [`seed_install_operation`] removed, for the
/// secret screens only; any other body unchanged.
pub(super) fn without_seed_install_volume(body: &Value) -> Value {
    let mut screened = body.clone();
    if let Some(operation) = seed_install_operation(body)
        && let Some(generated) = seed_install_volume(&operation)
        && let Some(token) = seed_token_volume(&operation)
        && let Some(volumes) = screened
            .pointer_mut("/properties/template/volumes")
            .and_then(Value::as_array_mut)
    {
        let runtime = seed_runtime_volume(&operation);
        volumes.retain(|v| *v != generated && *v != token && *v != runtime);
    }
    screened
}

fn reader_invalid(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "reader_profile_invalid", message)
}

/// ITEM-012 readback for a reader operation: the resource as read now
/// declares exactly the storage its desired body does, live and on every
/// active revision ([`Observed::mounts`]), and, for an app, its whole
/// revision inventory was read. Never applied to writer operations.
fn storage_free(found: &Observed) -> Result<(), ApiError> {
    if found.mounts || found.revisions == Revisions::Incomplete {
        return Err(conflict(
            "reader_storage_unproven",
            "a reader operation's live resource declares volumes, volume mounts or a managed identity other than its desired body's, or its revisions could not all be read",
        ));
    }
    Ok(())
}

/// Whether a body declares a volume or a volume mount anywhere, in any
/// letter case (ITEM-012).
pub(super) fn mounts(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("volumes")
                || key.eq_ignore_ascii_case("volumeMounts")
                || mounts(value)
        }),
        Value::Array(items) => items.iter().any(mounts),
        _ => false,
    }
}

/// Every `volumes` or `volumeMounts` declaration in `value` (any depth or
/// letter case), by its exact JSON pointer, with object members that are
/// `null` dropped inside each declared value (ARM echoes unset members as
/// `null`). A declaration that is itself `null` is kept.
fn declarations(value: &Value) -> BTreeMap<String, Value> {
    fn strip(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k.clone(), strip(v)))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(strip).collect()),
            other => other.clone(),
        }
    }
    fn walk(value: &Value, path: &str, out: &mut BTreeMap<String, Value>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    let at = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                    if key.eq_ignore_ascii_case("volumes")
                        || key.eq_ignore_ascii_case("volumeMounts")
                    {
                        out.insert(at, strip(value));
                    } else {
                        walk(value, &at, out);
                    }
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    walk(item, &format!("{path}/{index}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    walk(value, "", &mut out);
    out
}

/// Whether a body declares an ACA Secret volume anywhere: inside any
/// `volumes` declaration (any depth or letter case), an object whose
/// `storageType` is `Secret` or that carries a `secrets` list, in any
/// letter case. Well-formed or not, so a malformed reader delivery is
/// still seen as one (the reader delivery slice).
pub(super) fn secret_volume(body: &Value) -> bool {
    fn secret(value: &Value) -> bool {
        match value {
            Value::Object(map) => map.iter().any(|(key, value)| {
                key.eq_ignore_ascii_case("secrets")
                    || (key.eq_ignore_ascii_case("storageType")
                        && value
                            .as_str()
                            .is_some_and(|kind| kind.eq_ignore_ascii_case("Secret")))
                    || secret(value)
            }),
            Value::Array(items) => items.iter().any(secret),
            _ => false,
        }
    }
    declarations(body).values().any(secret)
}

/// The reader delivery slice: whether `found` (a live resource or one of
/// its listed revisions) declares storage other than exactly `desired`'s
/// (none for an unmapped resource), so storage added, removed or changed
/// out of band is seen even where the subset digest is not.
pub(super) fn storage_drift(desired: Option<&Value>, found: &Value) -> bool {
    declarations(found) != desired.map(declarations).unwrap_or_default()
        || desired.is_some_and(|body| {
            matches!(reader_delivery(body), Ok(Some(_))) && !replica_storage_matches(body, found)
        })
}

/// Supplement the subset digest for single-container readers and successor
/// writers. ACA can omit both defaults on a revision even when the app
/// reports them. An explicit reader profile is not a Consumption default.
pub(super) fn replica_storage_matches(body: &Value, found: &Value) -> bool {
    let profile = &["properties", "workloadProfileName"];
    match at(found, profile) {
        Ok(None) => {}
        Ok(Some(Value::String(live))) => match at(body, profile) {
            Ok(None) if live == "Consumption" => {}
            Ok(Some(Value::String(stated))) if live == stated => {}
            _ => return false,
        },
        _ => return false,
    }
    let Ok(Some(template)) = at(found, &["properties", "template"]) else {
        return false;
    };
    match at(template, &["initContainers"]) {
        Ok(None | Some(Value::Null)) => {}
        Ok(Some(Value::Array(init))) if init.is_empty() => {}
        _ => return false,
    }
    let Ok(Some(Value::Array(containers))) = at(template, &["containers"]) else {
        return false;
    };
    let [container] = containers.as_slice() else {
        return false;
    };
    if ["cpu", "memory"]
        .iter()
        .any(|key| at(container, &["resources", key]).is_err())
    {
        return false;
    }
    let resources = body.pointer("/properties/template/containers/0/resources");
    let expected = resources.and_then(|r| r.get("ephemeralStorage"));
    match at(container, &["resources", "ephemeralStorage"]) {
        Ok(None) => expected.is_none(),
        Ok(Some(echo)) => match expected {
            Some(stated) => stated == echo,
            None => seed::custody::delivery::ephemeral_default(resources)
                .is_some_and(|size| echo == size),
        },
        Err(_) => false,
    }
}

/// ha-reader-identity-contract: where `desired` states a top-level
/// `identity`, whether the live `found` declares any other: its
/// `identity` missing or spelled twice, another `type`, or another set of
/// `userAssignedIdentities` (IDs compared case-insensitively; ARM's echoed
/// principal and client IDs ignored). The subset digest cannot see an
/// identity or registry credentials added out of band. A body stating
/// no identity is not compared.
/// Declaration consistency only: never proof of what the identity may access.
pub(super) fn identity_drift(desired: Option<&Value>, found: &Value) -> bool {
    fn assigned(identity: &Value) -> Option<(&Value, BTreeSet<String>)> {
        let ids = one(identity, "userAssignedIdentities")?.as_object()?;
        Some((
            one(identity, "type")?,
            ids.keys().map(|id| id.to_ascii_lowercase()).collect(),
        ))
    }
    let Some(body) = desired else {
        return false;
    };
    let Some(want) = body.get("identity") else {
        return false;
    };
    match (assigned(want), one(found, "identity").and_then(assigned)) {
        (Some(want), Some(actual)) => want != actual || registry_drift(body, found),
        _ => true,
    }
}

const REGISTRIES: &[&str] = &["properties", "configuration", "registries"];

/// A managed pull may read back with ACA's empty credential fields.
/// Legacy password-based registries retain the normal digest comparison.
fn registry_drift(body: &Value, found: &Value) -> bool {
    let entries = match at(body, REGISTRIES) {
        Ok(Some(Value::Array(entries))) => entries,
        // An identity-only comparison (no app properties) has no pull policy.
        Ok(None) if body.get("properties").is_some() => {
            return match at(found, REGISTRIES) {
                Ok(None | Some(Value::Null)) => false,
                Ok(Some(Value::Array(entries))) => !entries.is_empty(),
                _ => true,
            };
        }
        _ => return false,
    };
    let [want] = entries.as_slice() else {
        return false;
    };
    let Some(identity) = want.get("identity").and_then(Value::as_str) else {
        return false;
    };
    let Ok(Some(Value::Array(live))) = at(found, REGISTRIES) else {
        return true;
    };
    let [Value::Object(entry)] = live.as_slice() else {
        return true;
    };
    entry.get("server") != want.get("server")
        || entry
            .get("identity")
            .and_then(Value::as_str)
            .is_none_or(|id| !id.eq_ignore_ascii_case(identity))
        || !(entry.len() == 2
            || (entry.len() == 4
                && entry.get("username").and_then(Value::as_str) == Some("")
                && entry.get("passwordSecretRef").and_then(Value::as_str) == Some("")))
}

/// Encrypted installers and readers may pull their pinned image with the
/// app's sole identity. A declaration is not evidence of an AcrPull grant.
pub(super) fn image_registry_matches(body: &Value, identity: &str) -> bool {
    let entries = match at(body, REGISTRIES) {
        Ok(None) => return true,
        Ok(Some(Value::Array(entries))) => entries,
        _ => return false,
    };
    let [Value::Object(entry)] = entries.as_slice() else {
        return false;
    };
    let Some((server, repository)) = body
        .pointer("/properties/template/containers/0/image")
        .and_then(Value::as_str)
        .and_then(|image| image.split_once('/'))
    else {
        return false;
    };
    server.strip_suffix(".azurecr.io").is_some_and(|name| {
        (5..=50).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    }) && repository.starts_with(|c: char| c.is_ascii_alphanumeric())
        && entry.len() == 2
        && entry.get("server").and_then(Value::as_str) == Some(server)
        && entry
            .get("identity")
            .and_then(Value::as_str)
            .is_some_and(|id| id.eq_ignore_ascii_case(identity))
}

/// `key` of the object `value`, spelled once in any letter case.
fn one<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let map = value.as_object()?;
    let mut spelled = map.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key));
    match (spelled.next(), spelled.next()) {
        (Some((_, value)), None) => Some(value),
        _ => None,
    }
}

/// ha-reader-materialization-contract: where `desired` declares the reader
/// layout, whether the live `found` app's `configuration.secrets` names any
/// set other than exactly that generation's projected secrets plus each
/// `secretRef` the desired containers' `env` names (the token's existing
/// reference). Names are compared exactly and as a set; a duplicate, a
/// missing, twice-spelled or non-list `secrets`, an unnamed entry, or an
/// entry stating anything but its `name` (an inline value, a Key Vault URL
/// or identity) is drift. ARM's GET echoes no values, so a match proves only
/// which names exist, never their contents. A body without the reader
/// layout (a writer's) is not compared.
pub(super) fn secret_drift(desired: Option<&Value>, found: &Value) -> bool {
    desired
        .and_then(reader_secret_names)
        .is_some_and(|want| secret_inventory_drift(want, found))
}

pub(super) fn secret_inventory_drift(want: BTreeSet<String>, found: &Value) -> bool {
    let live = one(found, "properties")
        .and_then(|p| one(p, "configuration"))
        .and_then(|c| one(c, "secrets"))
        .and_then(Value::as_array);
    let Some(live) = live else {
        return true;
    };
    let mut seen = BTreeSet::new();
    for entry in live {
        let Some(map) = entry.as_object() else {
            return true;
        };
        if map.iter().any(|(k, v)| k != "name" && !v.is_null()) {
            return true;
        }
        match map.get("name").and_then(Value::as_str) {
            Some(name) if seen.insert(name.to_owned()) => {}
            _ => return true,
        }
    }
    seen != want
}

/// The reader template's non-secret projection-witness binding variables
/// (`secret_projection`), in the order `New-VLiteHaAppTemplate` emits them.
pub(super) const READER_PROJECTION_ENV: [&str; 4] = [
    crate::server::secret_projection::ENV_DEPLOYMENT_ID,
    crate::server::secret_projection::ENV_APP_NAME,
    crate::server::secret_projection::ENV_ROLE,
    crate::server::secret_projection::ENV_GENERATION,
];

/// An env entry that is exactly `{name: <binding variable>, value: <string>}`.
fn projection_binding(entry: &Value) -> bool {
    entry.as_object().is_some_and(|map| {
        map.len() == 2
            && map.get("value").is_some_and(Value::is_string)
            && map
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| READER_PROJECTION_ENV.contains(&name))
    })
}

/// The exact secret names a reader body declaring the reader layout needs:
/// its generation's projections, its startup token's secret if it declares
/// the token volume, plus each `secretRef` its containers' `env` names.
/// `None` for a body without the layout (or an invalid one).
pub(super) fn reader_secret_names(desired: &Value) -> Option<BTreeSet<String>> {
    let delivery = reader_delivery(desired).ok()??;
    let mut want: BTreeSet<String> = delivery
        .projections
        .into_iter()
        .map(|(name, _)| name)
        .chain(delivery.token)
        .collect();
    let containers = desired
        .pointer("/properties/template/containers")
        .and_then(Value::as_array);
    for container in containers.into_iter().flatten() {
        let env = container.get("env").and_then(Value::as_array);
        for var in env.into_iter().flatten() {
            if let Some(name) = var.get("secretRef").and_then(Value::as_str) {
                want.insert(name.to_owned());
            }
        }
    }
    Some(want)
}
/// The reader delivery slice (offline): the reader layout that
/// `deploy/azure-container-apps/ha/templates.ps1` generates. Before W-AUTH
/// (batch 74) it had only these projections; the current template adds the
/// startup token's own Secret volume ([`reader_token_layout`],
/// R-WAUTH-READER-ADOPTION), never one of these projections.
/// Each projection is an existing ACA secret `<prefix>-g<N>` (all of one
/// generation `N`) projected as `<file>` under [`READER_SECRET_MOUNT`], in
/// this order: the order `New-VLiteHaAppTemplate` emits
/// (`$files.Keys | Sort-Object`, by secret prefix).
pub(super) const READER_PROJECTIONS: [(&str, &str); 5] = [
    ("archive-target", "archive-target.json"),
    ("backend-trust", "trust.json"),
    ("control-target", "control-target.json"),
    ("reader-config", "reader.json"),
    ("verify", "public-keys.json"),
];
/// The longest supported container app secret name. The first-party
/// `az containerapp secret set` documentation states 20-character secret
/// keys; the REST limit is unverified, so readers keep to the stricter one.
pub(super) const SECRET_NAME_MAX: usize = 20;

/// A supported container app secret name: 1-[`SECRET_NAME_MAX`] lowercase
/// letters, digits, `-` and `.`, starting and ending with a letter or digit.
pub(super) fn secret_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=SECRET_NAME_MAX).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-.".contains(c))
}

/// Whether `generation` is a supported reader secret generation: `N >= 1`
/// whose every projection name `<prefix>-g<N>`, and the startup token's
/// `backend-token-g<N>`, is a [`secret_name`]. An oversized generation is
/// refused, never truncated or renamed.
pub(super) fn reader_generation(generation: u64) -> bool {
    generation >= 1
        && READER_PROJECTIONS
            .iter()
            .map(|(prefix, _)| *prefix)
            .chain([READER_TOKEN_PREFIX])
            .all(|prefix| secret_name(&format!("{prefix}-g{generation}")))
}
/// Where the secret volume is mounted.
pub(super) const READER_SECRET_MOUNT: &str = "/run/vlite";
/// Where the replica-local EmptyDir is mounted: the follower directory.
pub(super) const READER_DATA_MOUNT: &str = "/data";
/// The current template's startup token (W-AUTH): the ACA secret
/// `backend-token-g<N>` projected alone as [`READER_TOKEN_FILE`] by its own
/// Secret volume, outside [`READER_SECRET_MOUNT`] and so outside every
/// projection digest and readiness witness.
pub(super) const READER_TOKEN_PREFIX: &str = "backend-token";
pub(super) const READER_TOKEN_MOUNT: &str = "/run/vlite-token";
pub(super) const READER_TOKEN_FILE: &str = "/run/vlite-token/backend.token";
const CONFIG_VOLUME: &str = "vlite-config";
const TOKEN_VOLUME: &str = "vlite-token";
const DATA_VOLUME: &str = "vlite-data";
const DELIVERY: &str = "a reader profile may declare only its owned app's replica-local EmptyDir, one generation of the reader layout's ACA secret file projections and, optionally, that generation's startup token volume";

/// A reader app's declared delivery: which existing ACA secret each
/// projected file names. A declaration only: it is not qualified
/// isolation, not a source or materialization of those secrets and no
/// proof of their contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Delivery {
    /// The one secret generation every projection names.
    pub(super) generation: u64,
    /// `(secret reference, absolute projected path)`, in layout order.
    pub(super) projections: Vec<(String, String)>,
    /// The startup token's secret (`backend-token-g<N>`, at
    /// [`READER_TOKEN_FILE`]) when the body declares the current template's
    /// token volume ([`reader_token_layout`]); never one of `projections`.
    pub(super) token: Option<String>,
}

/// The pre-W-AUTH reader layout's `(volumes, volumeMounts)` at
/// `generation` (ha-reader-profile-generation): the projections and the
/// EmptyDir; the token then comes from `VLITE_AUTH_TOKEN`.
pub(super) fn reader_layout(generation: u64) -> (Value, Value) {
    layout(generation, false)
}

/// The current template's reader layout at `generation`
/// (R-WAUTH-READER-ADOPTION): [`reader_layout`] with the startup token's
/// Secret volume and mount between the projections and the EmptyDir.
pub(super) fn reader_token_layout(generation: u64) -> (Value, Value) {
    layout(generation, true)
}

fn layout(generation: u64, token: bool) -> (Value, Value) {
    let secrets: Vec<Value> = READER_PROJECTIONS
        .iter()
        .map(|(prefix, file)| {
            serde_json::json!({"secretRef": format!("{prefix}-g{generation}"), "path": file})
        })
        .collect();
    let mut volumes = vec![serde_json::json!(
        {"name": CONFIG_VOLUME, "storageType": "Secret", "secrets": secrets}
    )];
    let mut mounts = vec![serde_json::json!(
        {"volumeName": CONFIG_VOLUME, "mountPath": READER_SECRET_MOUNT}
    )];
    if token {
        let file = READER_TOKEN_FILE
            .strip_prefix(READER_TOKEN_MOUNT)
            .and_then(|rest| rest.strip_prefix('/'))
            .expect("token file is under its mount");
        volumes.push(serde_json::json!({
            "name": TOKEN_VOLUME,
            "storageType": "Secret",
            "secrets": [{"secretRef": format!("{READER_TOKEN_PREFIX}-g{generation}"), "path": file}]
        }));
        mounts.push(serde_json::json!(
            {"volumeName": TOKEN_VOLUME, "mountPath": READER_TOKEN_MOUNT}
        ));
    }
    volumes.push(serde_json::json!({"name": DATA_VOLUME, "storageType": "EmptyDir"}));
    mounts.push(serde_json::json!(
        {"volumeName": DATA_VOLUME, "mountPath": READER_DATA_MOUNT}
    ));
    (Value::Array(volumes), Value::Array(mounts))
}

/// The reader layout's `(volumes, volumeMounts)` at `generation`.
#[cfg(test)]
pub(super) fn delivery_for_test(generation: u64) -> (Value, Value) {
    reader_layout(generation)
}

/// The reader layout as `New-VLiteHaReaderTemplate`
/// (`deploy/azure-container-apps/ha/templates.ps1`) emitted it before W-AUTH
/// (batch 74): a pure offline run at `SecretGeneration = 7` with the
/// `ha/test.ps1` fixture configuration, `properties.template.volumes` and the
/// container's `volumeMounts` through `ConvertTo-Json -Compress`. Names and
/// paths only: the generator's secret values are never part of the layout.
/// The current template's layout is [`GENERATED_READER_TEMPLATE`].
#[cfg(test)]
pub(super) const GENERATED_READER_VOLUMES: &str = r#"[{"name":"vlite-config","storageType":"Secret","secrets":[{"path":"archive-target.json","secretRef":"archive-target-g7"},{"path":"trust.json","secretRef":"backend-trust-g7"},{"path":"control-target.json","secretRef":"control-target-g7"},{"path":"reader.json","secretRef":"reader-config-g7"},{"path":"public-keys.json","secretRef":"verify-g7"}]},{"name":"vlite-data","storageType":"EmptyDir"}]"#;
#[cfg(test)]
pub(super) const GENERATED_READER_MOUNTS: &str = r#"[{"volumeName":"vlite-config","mountPath":"/run/vlite"},{"volumeName":"vlite-data","mountPath":"/data"}]"#;
/// The current `New-VLiteHaReaderTemplate` output (names and paths only) at
/// `SecretGeneration = 7`: volumes, mounts, args, env and secret names.
/// `ha/test.ps1` regenerates the template and compares it with this file,
/// so the Rust reader inputs are tested against the actual generator.
#[cfg(test)]
pub(super) const GENERATED_READER_TEMPLATE: &str =
    include_str!("../../../tests/fixtures/ha/reader-template-g7.json");

/// The reader delivery slice: `None` if `body` declares no `volumes` or
/// `volumeMounts` at all; the [`Delivery`] if it declares exactly the
/// reader layout (at `properties.template.volumes` and the one container's
/// `volumeMounts`, exact keys, order and letter case, one supported
/// generation ([`reader_generation`]) in canonical decimal); otherwise
/// refused. Any other volume, source, storage name, sub-path, mount,
/// container or extra key is refused.
pub(super) fn reader_delivery(body: &Value) -> Result<Option<Delivery>, ApiError> {
    let found = declarations(body);
    if found.is_empty() {
        return Ok(None);
    }
    let refuse = || reader_invalid(DELIVERY);
    let keys: Vec<&str> = found.keys().map(String::as_str).collect();
    if keys
        != [
            "/properties/template/containers/0/volumeMounts",
            "/properties/template/volumes",
        ]
    {
        return Err(refuse());
    }
    let containers = body
        .pointer("/properties/template/containers")
        .and_then(Value::as_array)
        .ok_or_else(refuse)?;
    if containers.len() != 1 {
        return Err(refuse());
    }
    let secrets = body
        .pointer("/properties/template/volumes/0/secrets")
        .and_then(Value::as_array)
        .ok_or_else(refuse)?;
    let generation = secrets
        .first()
        .and_then(|entry| entry.get("secretRef"))
        .and_then(Value::as_str)
        .and_then(|name| name.strip_prefix(READER_PROJECTIONS[0].0))
        .and_then(|rest| rest.strip_prefix("-g"))
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0'))
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| reader_generation(*n))
        .ok_or_else(refuse)?;
    // Raw values, not `declarations`' null-stripped ones: the retained body
    // must state one layout exactly.
    let volumes_now = body.pointer("/properties/template/volumes");
    let mounts_now = body.pointer("/properties/template/containers/0/volumeMounts");
    let token = [false, true]
        .into_iter()
        .find(|token| {
            let (volumes, mounts) = layout(generation, *token);
            volumes_now == Some(&volumes) && mounts_now == Some(&mounts)
        })
        .ok_or_else(refuse)?;
    let projections = READER_PROJECTIONS
        .iter()
        .map(|(prefix, file)| {
            (
                format!("{prefix}-g{generation}"),
                format!("{READER_SECRET_MOUNT}/{file}"),
            )
        })
        .collect();
    Ok(Some(Delivery {
        generation,
        projections,
        token: token.then(|| format!("{READER_TOKEN_PREFIX}-g{generation}")),
    }))
}

/// A profile body is an object without secret material or the owner tag;
/// an app's runs a single revision.
fn check_body(body: &Value, app: bool) -> Result<(), ApiError> {
    if !body.is_object() {
        return Err(invalid("every writer profile body must be a JSON object"));
    }
    match at(body, &["tags"])? {
        None => {}
        Some(Value::Object(tags)) if !tags.keys().any(|k| k.eq_ignore_ascii_case(OWNER_TAG)) => {}
        Some(_) => {
            return Err(invalid(
                "writer profile tags must be an object without the owner tag",
            ));
        }
    }
    let mode = ["properties", "configuration", "activeRevisionsMode"];
    if app && at(body, &mode)?.and_then(Value::as_str) != Some("Single") {
        return Err(invalid(
            "every container app must use activeRevisionsMode Single",
        ));
    }
    Ok(())
}

/// Screen the exact document before retaining it, and again on worker recovery
/// (existing operations may have been accepted before the admission check).
pub(super) fn writer_input(bytes: &[u8]) -> Result<Value, ApiError> {
    let value = unique(bytes)?;
    // Candidate C: only the exact generated installer's bundle volume is
    // exempt from the screen; the retained value is kept as given.
    let mut screened = value.clone();
    if let Some(entries) = screened.get_mut("resources").and_then(Value::as_array_mut) {
        for body in entries.iter_mut().filter_map(|entry| entry.get_mut("body")) {
            *body = without_seed_install_volume(body);
        }
    }
    if secret(&screened) {
        Err(secret_material())
    } else {
        Ok(value)
    }
}

fn unique(bytes: &[u8]) -> Result<Value, ApiError> {
    let UniqueJson(value) = serde_json::from_slice(bytes)
        .ok()
        .filter(|UniqueJson(value)| value.is_object())
        .ok_or_else(|| invalid("writer profile does not match the deployment profile schema"))?;
    Ok(value)
}

fn secret_material() -> ApiError {
    invalid("writer profile bodies must not carry secret material")
}

/// Whether a body carries secret material: the key-name heuristic exempts
/// references (`…SecretRef`), every `env` (case-insensitive) must be an array
/// of objects with only a non-empty `name` and one string source, and command
/// arguments must not contain recognizable inline credentials.
fn secret(value: &Value) -> bool {
    const NON_SECRET_ENV: [&str; 16] = [
        "VLITE_SERVE_MODE",
        "VLITE_TRUSTED_PROXY",
        "VLITE_ADMIN_DIR",
        "VLITE_ADMIN_USERNAME",
        "VLITE_SESSION_IDLE_MINUTES",
        "VLITE_SESSION_MAX_HOURS",
        "VLITE_AUTO_MAINTENANCE_INTERVAL_SECS",
        "VLITE_BACKUP_INTERVAL_SECS",
        "VLITE_BACKUP_RETENTION_ENABLED",
        "VLITE_BACKUP_RETAIN_LAST",
        "VLITE_BACKUP_RETAIN_DAYS",
        "VLITE_BACKUP_DRILL_EVERY",
        "VLITE_BACKUP_DRILL_MAX_BYTES",
        "VLITE_SLOW_QUERY_MS",
        "VLITE_METRICS_WITH_MEMORY",
        "RUST_LOG",
    ];
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase();
            (!key.ends_with("secretref") && credential_name(&key.replace(['-', '_'], "")))
                || (key == "env"
                    && !value.as_array().is_some_and(|entries| {
                        entries.iter().all(|entry| {
                            let Some(entry) = entry.as_object() else {
                                return false;
                            };
                            let Some(name) = entry.get("name").and_then(Value::as_str) else {
                                return false;
                            };
                            entry.len() == 2
                                && !name.is_empty()
                                && match (entry.get("secretRef"), entry.get("value")) {
                                    (Some(Value::String(_)), None) => true,
                                    (None, Some(Value::String(_))) => {
                                        NON_SECRET_ENV.contains(&name)
                                    }
                                    _ => false,
                                }
                        })
                    }))
                || (key == "args" || key == "command") && command_has_secret(value)
                || secret(value)
        }),
        Value::Array(items) => items.iter().any(secret),
        _ => false,
    }
}

// Both callers pass lowercase names with option/assignment separators removed.
fn credential_name(name: &str) -> bool {
    matches!(
        name,
        "token"
            | "accesstoken"
            | "refreshtoken"
            | "idtoken"
            | "authtoken"
            | "bearertoken"
            | "apikey"
            | "vliteauthtoken"
            | "vlitereadonlytoken"
            | "vliteencryptionkey"
            | "vliteencryptionkeyhex"
            | "vliteembeddingkey"
    ) || [
        "password",
        "secret",
        "connectionstring",
        "accountkey",
        "sastoken",
        "sharedkey",
        "privatekey",
    ]
    .iter()
    .any(|part| name.contains(part))
}

fn command_has_secret(value: &Value) -> bool {
    let Some(args) = value.as_array() else {
        return true;
    };
    // ARM command and args are string arrays. Scan across their boundaries
    // as well as within each argument (e.g. a header and its value).
    let mut text = String::new();
    for arg in args {
        let Some(arg) = arg.as_str() else { return true };
        text.push_str(arg);
        text.push(' ');
    }
    text.make_ascii_lowercase();
    if text.contains("-----begin") && text.contains("private key-----") {
        return true;
    }
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let token = word.trim_matches(['"', '\'', ',', ';']);
        if (token.trim_end_matches(':') == "bearer" && words.peek().is_some())
            || command_token_has_secret(token)
        {
            return true;
        }
    }
    false
}

fn command_token_has_secret(token: &str) -> bool {
    if token.starts_with("bearer:")
        || token.starts_with("bearer%20")
        || token
            .split(['=', ':', '"', '\''])
            .any(|s| s.starts_with("vlk_"))
        || token.split(['?', '&', ';']).any(|s| s.starts_with("sig="))
        || [
            "accountkey=",
            "client_secret=",
            "access_token=",
            "refresh_token=",
        ]
        .iter()
        .any(|marker| token.contains(marker))
    {
        return true;
    }

    let option = token.split('=').next().unwrap_or(token);
    if option.contains('/')
        || option.ends_with("_file")
        || option.ends_with("-file")
        || option.ends_with("_path")
        || option.ends_with("-path")
    {
        return false;
    }
    let compact_option: String = option
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    credential_name(&compact_option)
        || ["passwd", "token", "credential", "apikey"]
            .iter()
            .any(|name| compact_option.contains(name))
}

/// The value at `path`, None where a step is absent or not an object. ARM
/// may read a key in another letter case, so every key on the path must be
/// spelled exactly and without another-case twin: a body never states one
/// value to these checks and another to ARM.
pub(super) fn at<'a>(mut value: &'a Value, path: &[&str]) -> Result<Option<&'a Value>, ApiError> {
    for key in path {
        let Value::Object(map) = value else {
            return Ok(None);
        };
        let mut spelled = map.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key));
        value = match (spelled.next(), spelled.next()) {
            (None, _) => return Ok(None),
            (Some((k, v)), None) if k.as_str() == *key => v,
            _ => {
                return Err(invalid(
                    "a writer profile body spells a key the schema reads in another letter case",
                ));
            }
        };
    }
    Ok(Some(value))
}

/// An owned app's peak demand in millicores and MiB: every container and
/// init container at `maxReplicas`, twice for the overlap of a
/// single-revision rollout. Integer arithmetic only, every step checked.
fn demand(body: &Value) -> Result<(u64, u64), ApiError> {
    let replicas = at(body, &["properties", "template", "scale", "maxReplicas"])?
        .and_then(Value::as_u64)
        .filter(|replicas| *replicas >= 1)
        .ok_or_else(|| {
            invalid("an owned container app needs an integral maxReplicas of at least 1")
        })?;
    let containers = at(body, &["properties", "template", "containers"])?
        .and_then(Value::as_array)
        .filter(|containers| !containers.is_empty())
        .ok_or_else(|| invalid("an owned container app needs at least one container"))?;
    let init: &[Value] = match at(body, &["properties", "template", "initContainers"])? {
        None => &[],
        Some(Value::Array(init)) => init,
        Some(_) => return Err(invalid("initContainers must be a list")),
    };
    let (mut cores_milli, mut memory_mib) = (0u64, 0u64);
    for container in containers.iter().chain(init) {
        let cpu = millicores(at(container, &["resources", "cpu"])?).ok_or_else(|| {
            invalid("every container needs a positive cpu with at most 3 decimals")
        })?;
        let memory = mebibytes(at(container, &["resources", "memory"])?)
            .ok_or_else(|| invalid("every container needs a positive memory of whole MiB in Gi"))?;
        cores_milli = cores_milli.checked_add(cpu).ok_or_else(out_of_range)?;
        memory_mib = memory_mib.checked_add(memory).ok_or_else(out_of_range)?;
    }
    let factor = replicas.checked_mul(2).ok_or_else(out_of_range)?;
    Ok((
        cores_milli.checked_mul(factor).ok_or_else(out_of_range)?,
        memory_mib.checked_mul(factor).ok_or_else(out_of_range)?,
    ))
}

fn out_of_range() -> ApiError {
    invalid("the writer profile's peak demand is out of range")
}

/// A cpu, a positive JSON number of cores with at most 3 decimals, in
/// millicores. Without `arbitrary_precision`, the number's text is the
/// shortest that round-trips it (`0.5`, `2`, `1e-7`).
fn millicores(cpu: Option<&Value>) -> Option<u64> {
    let Some(Value::Number(cpu)) = cpu else {
        return None;
    };
    let text = cpu.to_string();
    let decimals = text
        .split_once('.')
        .map_or(0, |(_, fraction)| fraction.len());
    scaled(&text, 1000).filter(|milli| decimals <= 3 && *milli > 0)
}

/// A memory, a positive `<decimal>Gi` string of whole MiB, in MiB.
fn mebibytes(memory: Option<&Value>) -> Option<u64> {
    let gibibytes = memory?.as_str()?.strip_suffix("Gi")?;
    scaled(gibibytes, 1024).filter(|mib| *mib > 0)
}

/// A plain decimal (`2`, `0.5`: no sign, exponent or space) times `unit`,
/// when that is a whole number that fits.
fn scaled(decimal: &str, unit: u64) -> Option<u64> {
    let (whole, fraction) = decimal.split_once('.').unwrap_or((decimal, "0"));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(fraction) {
        return None;
    }
    let fraction = fraction.trim_end_matches('0');
    let scale = 10u64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    let part = match fraction {
        "" => 0,
        fraction => fraction.parse::<u64>().ok()?.checked_mul(unit)?,
    };
    if part % scale != 0 {
        return None;
    }
    (whole.parse::<u64>().ok()?.checked_mul(unit)?).checked_add(part / scale)
}

/// Qualification evidence for the profile (feature-aca-ha gates). Outside
/// tests only [`preflight_evidence`] constructs it, bound to one profile
/// ([`Profile::binding`]).
pub(super) struct Qualification {
    profile: Option<String>,
}
/// Proven quota headroom in the target environment, bound like
/// [`Qualification`].
pub(super) struct QuotaProof {
    headroom: Demand,
    profile: Option<String>,
}
/// An approved cost budget (OD-006), bound like [`Qualification`].
pub(super) struct BudgetApproval {
    profile: Option<String>,
}

#[cfg(test)]
impl Qualification {
    pub(super) fn for_test() -> Self {
        Self { profile: None }
    }
}

#[cfg(test)]
impl QuotaProof {
    pub(super) fn for_test(headroom: Demand) -> Self {
        Self {
            headroom,
            profile: None,
        }
    }
}

#[cfg(test)]
impl BudgetApproval {
    pub(super) fn for_test() -> Self {
        Self { profile: None }
    }
}

/// Whether a proof bound to `bound` covers `profile` (an unbound test proof
/// covers any).
fn covers(bound: Option<&String>, profile: &Profile) -> bool {
    bound.is_none_or(|bound| *bound == profile.binding())
}

/// A profile that passed [`preflight`]; the only input `provision` takes.
pub(super) struct Preflighted {
    profile: Profile,
}

impl Preflighted {
    /// Whether provisioning it creates anything (an owned resource).
    pub(super) fn creates(&self) -> bool {
        self.profile
            .resources
            .iter()
            .any(|desired| desired.ownership == Ownership::Owned)
    }

    /// [`Driver::provision`]'s seed refusals for `operation_id`'s create,
    /// reading nothing: the seeded launch, the key's intent binding, then
    /// any encrypted (`secret_reference`) create, which no driver attempt
    /// provisions. The worker runs it before its adapter and claim.
    pub(super) fn seed_gate(&self, operation_id: &str) -> Result<(), ApiError> {
        self.profile.seed_launch()?;
        self.profile.seed_key_binding(operation_id)?;
        if matches!(
            self.profile.seed_configuration,
            Some(SeedConfiguration {
                encryption: SeedEncryption::SecretReference { .. },
                ..
            })
        ) {
            return Err(conflict(
                "seed_key_provenance_unproven",
                "the writer key's materialization and authenticated provenance are not proven",
            ));
        }
        Ok(())
    }
}

/// ITEM-011 preflight. Every missing proof is a `blocked` refusal (409),
/// never success, in this order.
pub(super) fn preflight(
    profile: Profile,
    qualification: Option<&Qualification>,
    quota: Option<&QuotaProof>,
    budget: Option<&BudgetApproval>,
) -> Result<Preflighted, ApiError> {
    if !profile.valid() {
        return Err(invalid("deployment profile is invalid"));
    }
    profile.seed_launch()?;
    let Some(qualification) = qualification else {
        return Err(conflict(
            "qualification_missing",
            "the profile has no accepted qualification evidence",
        ));
    };
    if !covers(qualification.profile.as_ref(), &profile) {
        return Err(conflict(
            "qualification_mismatch",
            "the qualification evidence was accepted for another profile",
        ));
    }
    let Some(quota) = quota else {
        return Err(conflict(
            "quota_unproven",
            "no quota proof covers the profile's peak demand",
        ));
    };
    if !covers(quota.profile.as_ref(), &profile) {
        return Err(conflict(
            "quota_mismatch",
            "the quota proof was read for another profile",
        ));
    }
    let (peak, room) = (profile.peak, quota.headroom);
    if peak.apps > room.apps
        || peak.cores_milli > room.cores_milli
        || peak.memory_mib > room.memory_mib
    {
        return Err(conflict(
            "quota_exceeded",
            "the profile's peak demand exceeds the proven quota headroom",
        ));
    }
    let Some(budget) = budget else {
        return Err(conflict(
            "budget_unapproved",
            "no approved cost budget covers the profile (OD-006)",
        ));
    };
    if !covers(budget.profile.as_ref(), &profile) {
        return Err(conflict(
            "budget_mismatch",
            "the budget approval was evaluated for another profile",
        ));
    }
    Ok(Preflighted { profile })
}

/// EPIC-005: proof that a reader's set pins are scoped to its tenant
/// (ITEM-008). [`evidence::collect_scope`] requires a complete authenticated
/// effective-rights read for isolated pins. No production provider exists, so
/// every production reader fleet still refuses `pin_scope_unproven`.
pub(super) struct PinScope {
    collected: Option<evidence::ScopeProof>,
}

/// EPIC-005: one reader replica as observed (enrollment and follower
/// status). [`evidence`] requires an independent verifier, never a replica's
/// self-report. No production source exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReplicaStatus {
    pub(super) replica: String,
    /// The reader app and revision the replica runs in: it counts only in
    /// the tenant's reader app's single active revision.
    pub(super) app: String,
    pub(super) revision: String,
    /// The verified set the replica serves.
    pub(super) set_id: String,
    /// Checkpoints advance the applied sequence without replacing the set.
    pub(super) applied_sequence: u64,
    pub(super) lineage: u64,
    pub(super) binding_generation: u64,
    pub(super) epoch: u64,
    /// Time since the replica last confirmed it serves the newest verified
    /// checkpoint, and its configured staleness bound (0: unset).
    pub(super) age_ms: u64,
    pub(super) bound_ms: u64,
    pub(super) failed: bool,
}

/// The writer authority and every reader replica, read together.
pub(super) struct FleetObservation {
    authority: authority::Record,
    replicas: Vec<ReplicaStatus>,
    collected: Option<evidence::FleetProof>,
}

/// Platform proof that a reader replica of `tenant`'s reader `app` stopped
/// at `stopped_unix_ms` (on the clock its pins were created by: OD-005).
/// Only tests construct it.
pub(super) struct ReplicaStopped {
    tenant: String,
    app: String,
    replica: String,
    stopped_unix_ms: u64,
}

#[cfg(test)]
impl PinScope {
    pub(super) fn for_test() -> Self {
        Self { collected: None }
    }
}

#[cfg(test)]
impl FleetObservation {
    pub(super) fn for_test(authority: authority::Record, replicas: Vec<ReplicaStatus>) -> Self {
        Self {
            authority,
            replicas,
            collected: None,
        }
    }
}

#[cfg(test)]
impl ReplicaStopped {
    pub(super) fn for_test(tenant: &str, app: &str, replica: &str, stopped_unix_ms: u64) -> Self {
        Self {
            tenant: tenant.to_owned(),
            app: app.to_owned(),
            replica: replica.to_owned(),
            stopped_unix_ms,
        }
    }
}

/// An app a reader plan names: the writer's, or the operation-owned reader.
#[derive(Clone, Debug, PartialEq, Eq)]
struct App {
    name: String,
    reader: bool,
}

/// A verified reader change (EPIC-005), as journaled at reservation: the
/// anchoring operation, the route it published (`planned`, the reserved
/// route), the route this change publishes (`target`), the reader endpoint
/// and every app the tenant owns.
struct ReaderPlan {
    planned: String,
    target: String,
    endpoint: Option<String>,
    apps: Vec<App>,
}

impl ReaderPlan {
    fn parse(plan: &str) -> Option<Self> {
        let mut words = plan.split(' ').skip(1);
        let planned = words.next()?.to_owned();
        let target = words.next()?.strip_prefix(TARGET)?.to_owned();
        let endpoint = match words.next()?.strip_prefix(ENDPOINT)? {
            NO_ENDPOINT => None,
            endpoint => Some(endpoint.to_owned()),
        };
        Some(Self {
            planned,
            target,
            endpoint,
            apps: words.map(app).collect(),
        })
    }

    fn readers(&self) -> impl Iterator<Item = &str> {
        self.apps
            .iter()
            .filter(|app| app.reader)
            .map(|app| app.name.as_str())
    }
}

/// The tenant's latest sealed receipt, its published route (ITEM-013: or
/// that route with the receipt's reader endpoint `withdrawn` by a cancelled
/// in-place change) and owned apps, and the slot's released operation and
/// terminal digest as read (what a reservation is bound to). A change plans
/// from `route`, the current route.
struct Anchor {
    operation_id: String,
    receipt: Receipt,
    route: Route,
    withdrawn: Option<String>,
    apps: Vec<App>,
    released: (String, String),
}

impl Anchor {
    /// The digest of the current route a change is planned from.
    fn planned(&self) -> String {
        control_state::route_digest(&self.route)
    }
}

/// ITEM-013: no reader app is a writer app. ARM resource IDs compare ASCII
/// case-insensitively (the `ArmClient` key convention), so a reader ID that
/// differs from a writer ID only in letter case names the writer and is
/// refused (`reader_app_mismatch`).
fn readers_disjoint(apps: &[App]) -> Result<(), ApiError> {
    let writers: std::collections::BTreeSet<String> = apps
        .iter()
        .filter(|app| !app.reader)
        .map(|app| app.name.to_ascii_lowercase())
        .collect();
    if apps
        .iter()
        .any(|app| app.reader && writers.contains(&app.name.to_ascii_lowercase()))
    {
        return Err(reader_aliases_writer());
    }
    Ok(())
}

fn reader_aliases_writer() -> ApiError {
    conflict(
        "reader_app_mismatch",
        "a reader app ID names one of the tenant's writer apps (ARM IDs compare case-insensitively)",
    )
}

fn app(word: &str) -> App {
    match word.strip_prefix(READER) {
        Some(name) => App {
            name: name.to_owned(),
            reader: true,
        },
        None => App {
            name: word.to_owned(),
            reader: false,
        },
    }
}

/// A reader endpoint fits one plan token.
fn endpoint_valid(endpoint: &str) -> bool {
    text(endpoint)
        && endpoint.len() <= 2048
        && endpoint != NO_ENDPOINT
        && !endpoint.chars().any(char::is_whitespace)
}

// ---------------------------------------------------------------- errors

/// The code of every cloud action whose outcome is unknown.
pub(super) const OUTCOME_UNKNOWN: &str = "cloud_outcome_unknown";

pub(super) fn unknown() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        OUTCOME_UNKNOWN,
        "the cloud action's outcome is unknown; resume the operation to reconcile it",
    )
}

fn ownership_conflict() -> ApiError {
    conflict(
        "resource_ownership_conflict",
        "the resource exists but this operation did not create it; it is never adopted",
    )
}

fn failed() -> ApiError {
    conflict(
        "cloud_action_failed",
        "the cloud refused or failed the action",
    )
}

/// A new delete or stop the adapter cannot dispatch: no server-enforced
/// ownership fence binds its owner check to the act ([`Arm::dispatches_new_deletes`],
/// [`Arm::dispatches_new_stops`]). Nothing was journaled or dispatched for it.
fn fence_unproven(verb: &Verb) -> ApiError {
    match verb {
        Verb::Delete => conflict(
            "delete_fence_unproven",
            "no server-enforced ownership fence is proven for a delete; no delete was \
             recorded or dispatched, and operator reconciliation is required",
        ),
        _ => conflict(
            "stop_fence_unproven",
            "no server-enforced ownership fence is proven for a stop; no stop was recorded \
             or dispatched, and operator reconciliation is required",
        ),
    }
}

/// The app is absent, or a complete inventory shows no active revision.
fn stopped(found: Option<&Observed>) -> bool {
    found.is_none_or(|found| {
        matches!(&found.revisions, Revisions::Complete(revisions)
            if revisions.iter().all(|r| !r.active))
    })
}

fn failure(code: &str) -> String {
    let code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(128)
        .collect();
    format!(
        "failed:{}",
        if code.is_empty() {
            "unspecified"
        } else {
            &code
        }
    )
}

// ---------------------------------------------------------------- driver

/// The journaled effects of one operation by one actuator attempt.
pub(super) struct Driver<'a> {
    ops: &'a Operations,
    arm: &'a dyn Arm,
    intent: &'a Intent,
    reader_admission: Option<(reader_inputs::CredentialEnrollment<'a>, u64)>,
    /// The owner and fence generation this attempt claimed: every journal
    /// mutation names it, so a superseded driver is refused before it can
    /// record (and so dispatch) anything.
    fence: Fence,
    polls: usize,
}

impl<'a> Driver<'a> {
    /// Claims the operation for `attempt` before anything can reach the
    /// port: taking over another attempt needs its `ActuatorStopped` proof
    /// at the journal's current fence generation.
    pub(super) fn new(
        ops: &'a Operations,
        arm: &'a dyn Arm,
        intent: &'a Intent,
        attempt: &str,
        prior: Option<&ActuatorStopped>,
        polls: usize,
    ) -> Result<Self, ApiError> {
        let fence = ops.claim(&intent.operation_id, attempt, prior)?;
        Ok(Self {
            ops,
            arm,
            intent,
            reader_admission: None,
            fence,
            polls,
        })
    }

    pub(super) fn with_reader_admission(
        mut self,
        admission: Option<(reader_inputs::CredentialEnrollment<'a>, u64)>,
    ) -> Self {
        self.reader_admission = admission;
        self
    }

    /// The fence this attempt claimed the operation at.
    pub(super) fn fence(&self) -> &Fence {
        &self.fence
    }

    fn op(&self) -> &str {
        &self.intent.operation_id
    }

    fn owner(&self) -> String {
        owner_of(self.intent)
    }

    fn read(&self, resource: &str) -> Result<Option<Observed>, ApiError> {
        self.arm.read(resource).map_err(|_| unknown())
    }

    /// Whether the adapter may dispatch a new `verb` (delete or stop).
    fn dispatches_new(&self, verb: &Verb) -> bool {
        match verb {
            Verb::Delete => self.arm.dispatches_new_deletes(),
            Verb::Stop => self.arm.dispatches_new_stops(),
            Verb::Put { .. } => self.arm.dispatches_new_creates(),
            Verb::Update { .. } => self.arm.dispatches_new_updates(),
        }
    }

    /// Before the route removal or unpublish that precedes stopping `apps`:
    /// refuses `stop_fence_unproven` when the adapter cannot dispatch a new
    /// stop and one of them, with no journaled stop step, is present, ours
    /// and not proven stopped (so its stop would need a new dispatch). Only
    /// reads: nothing is journaled, held, removed or dispatched. An absent
    /// or already-stopped app, or one already journaled (resumed by its
    /// own step), passes; so does one owned by anyone else, which the stop
    /// itself refuses as before.
    fn stops_admissible<'s>(
        &self,
        apps: impl IntoIterator<Item = &'s str>,
    ) -> Result<(), ApiError> {
        if self.arm.dispatches_new_stops() {
            return Ok(());
        }
        for app in apps {
            if self.step(&self.action(app, STOP_APP, "", true))?.is_some() {
                continue;
            }
            match self.read(app)? {
                Some(found)
                    if found.owner.as_deref() == Some(self.owner().as_str())
                        && !stopped(Some(&found)) =>
                {
                    return Err(fence_unproven(&Verb::Stop));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn action(&self, resource: &str, operation: &str, detail: &str, destructive: bool) -> Action {
        keyed(self.intent, resource, operation, detail, destructive)
    }

    fn settle(&self, sequence: u64, observed: &str) -> Result<(), ApiError> {
        self.ops
            .settle_fenced(self.op(), &self.fence, sequence, observed)
    }

    /// The latest step for `action` in the journal.
    fn step(&self, action: &Action) -> Result<Option<Step>, ApiError> {
        Ok(self
            .ops
            .journal(self.op())?
            .steps
            .into_iter()
            .rev()
            .find(|step| step.action == *action))
    }

    /// Polls the persisted cloud operation. Only a terminal poll result is
    /// [`Outcome::Succeeded`] or [`Outcome::Failed`]; no ID, a running or
    /// unknown operation after the budget, or a refused poll stay
    /// [`Outcome::Open`]: the operation may still act.
    fn wait(&self, arm_operation: Option<&str>) -> Outcome {
        let Some(operation) = arm_operation else {
            return Outcome::Open;
        };
        for _ in 0..self.polls {
            match self.arm.poll(operation) {
                Ok(Poll::Succeeded) => return Outcome::Succeeded,
                Ok(Poll::Failed(code)) => return Outcome::Failed(code),
                Ok(Poll::Running) | Err(_) => {}
            }
        }
        Outcome::Open
    }

    /// Records `action` and dispatches it once, persisting the returned
    /// cloud operation ID; a resume polls that ID instead. Returns the step
    /// and the operation's outcome, for the caller's readback.
    fn dispatch(
        &self,
        action: &Action,
        call: Call,
        scope: Option<&PinScope>,
    ) -> Result<Dispatched, ApiError> {
        // A fresh Managed reader send also rereads the admitted authority
        // after the record and any token refresh; a move refuses it. The
        // pin lease is checked before that (an expired one still wins) and
        // again after it, since the authority read can block.
        let enrollment = scope.and(self.reader_admission.map(|(proof, _)| proof));
        let pinned = |scope: &PinScope| {
            scope
                .check(self.intent, &self.fence)
                .map_err(|_| ArmError::ReaderCheck(evidence::unproven()))
        };
        let check = || {
            let Some(scope) = scope else {
                return Ok(());
            };
            pinned(scope)?;
            if let Some(proof) = &enrollment {
                proof.current().map_err(ArmError::ReaderCheck)?;
                pinned(scope)?;
            }
            Ok(())
        };
        match self.ops.record_fenced(self.op(), &self.fence, action)? {
            Decision::Settled(_) => Ok(Dispatched::Settled),
            Decision::Dispatch(sequence) => match self.arm.begin_checked(&call, &check) {
                Ok(operation) => {
                    self.ops
                        .observe_fenced(self.op(), &self.fence, sequence, &operation)?;
                    Ok(Dispatched::Pending(sequence, self.wait(Some(&operation))))
                }
                // The CAS spent the action. Settle only this known no-send;
                // never turn an uncertain request into a new dispatch.
                Err(ArmError::ReaderCheck(error)) => {
                    self.settle(sequence, &failure(error.code))?;
                    Err(error)
                }
                // The port guarantees a refused call took no effect, so
                // nothing at the name can be this dispatch's doing.
                Err(ArmError::Refused(code)) => Ok(Dispatched::Refused(sequence, code)),
                Err(ArmError::Unknown) => Ok(Dispatched::Pending(sequence, Outcome::Open)),
            },
            Decision::Reconcile(sequence) => {
                let step = self.step(action)?.ok_or_else(state_invalid)?;
                Ok(Dispatched::Pending(
                    sequence,
                    self.wait(step.arm_operation.as_deref()),
                ))
            }
        }
    }

    // ------------------------------------------------- ITEM-009

    /// Creates the operation-owned resources and verifies the pre-existing
    /// ones, in profile order, while the operation holds its reservation
    /// and no cancellation was requested.
    pub(super) fn provision(
        &self,
        objects: &Objects,
        preflighted: &Preflighted,
    ) -> Result<(), ApiError> {
        if self.intent.kind() != Kind::Create {
            return Err(invalid("only a create operation provisions resources"));
        }
        preflighted.seed_gate(&self.intent.operation_id)?;
        for desired in &preflighted.profile.resources {
            let (snapshot, _) = objects.read()?;
            match holds(&snapshot, self.intent) {
                Some(Slot::Reserved {
                    cancellation_requested: false,
                    ..
                }) => {}
                _ => {
                    return Err(conflict(
                        "operation_not_provisionable",
                        "the operation does not hold an uncancelled reservation",
                    ));
                }
            }
            match desired.ownership {
                Ownership::Verified => self.verify(desired)?,
                Ownership::Owned => self.create(desired, None, || Ok(()))?,
            }
        }
        Ok(())
    }

    fn prerequisite(&self, desired: &Desired) -> Result<Observed, ApiError> {
        let found = self.read(&desired.resource)?.ok_or_else(|| {
            conflict(
                "prerequisite_missing",
                "a prerequisite the profile names as pre-existing does not exist",
            )
        })?;
        if found
            .owner
            .as_deref()
            .is_some_and(|owner| owner.starts_with(OWNER_TAG) && owner != self.owner())
        {
            return Err(ownership_conflict());
        }
        if found.config_digest != desired.config_digest || !found.succeeded {
            return Err(conflict(
                "prerequisite_mismatch",
                "a pre-existing prerequisite does not match the profile",
            ));
        }
        Ok(found)
    }

    fn verify(&self, desired: &Desired) -> Result<(), ApiError> {
        let action = self.action(&desired.resource, VERIFY, &desired.config_digest, false);
        if let Some(Step {
            outcome: StepOutcome::Settled { .. },
            ..
        }) = self.step(&action)?
        {
            return Ok(());
        }
        self.prerequisite(desired)?;
        match self.ops.record_fenced(self.op(), &self.fence, &action)? {
            Decision::Dispatch(n) | Decision::Reconcile(n) => self.settle(n, "verified"),
            Decision::Settled(_) => Ok(()),
        }
    }

    fn create(
        &self,
        desired: &Desired,
        scope: Option<&PinScope>,
        admit: impl FnOnce() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let action = create_action(self.intent, desired);
        match self.step(&action)? {
            Some(Step {
                outcome: StepOutcome::Settled { observed },
                ..
            }) => return created(&observed),
            Some(_) => {}
            // A new create the adapter cannot make: refused before any read,
            // record or dispatch, so nothing is journaled for it.
            None if !self.arm.dispatches_new_creates() => {
                return Err(conflict(
                    "create_primitive_unproven",
                    "the ARM adapter has no proven create-only primitive; no create was recorded",
                ));
            }
            // Never adopt: anything there before the first dispatch is not ours.
            None if self.read(&desired.resource)?.is_some() => return Err(ownership_conflict()),
            None => admit()?,
        }
        let call = Call {
            resource: desired.resource.clone(),
            owner: self.owner(),
            verb: Verb::Put {
                config_digest: desired.config_digest.clone(),
            },
        };
        let (sequence, outcome) = match self.dispatch(&action, call, scope)? {
            Dispatched::Settled => {
                let step = self.step(&action)?.ok_or_else(state_invalid)?;
                return match step.outcome {
                    StepOutcome::Settled { observed } => created(&observed),
                    StepOutcome::Uncertain {} => Err(unknown()),
                };
            }
            Dispatched::Refused(sequence, code) => {
                self.settle(sequence, &failure(&code))?;
                return Err(failed());
            }
            Dispatched::Pending(sequence, outcome) => (sequence, outcome),
        };
        let found = self.read(&desired.resource)?;
        match &found {
            // Someone else's resource is no proof this dispatch is over:
            // while its operation may still act, the step stays unknown.
            Some(found)
                if found.owner.as_deref() != Some(self.owner().as_str())
                    && outcome == Outcome::Open =>
            {
                Err(unknown())
            }
            Some(found) if found.owner.as_deref() != Some(self.owner().as_str()) => {
                self.settle(sequence, "conflict")?;
                Err(ownership_conflict())
            }
            Some(found) => {
                if let Revisions::Complete(revisions) = &found.revisions
                    && revisions.iter().filter(|r| r.active).count() > 1
                {
                    return Err(conflict(
                        "revision_overlap",
                        "more than one revision is active; the outcome stays unresolved",
                    ));
                }
                if desired.app && found.revisions == Revisions::Incomplete {
                    return Err(ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "revision_inventory_incomplete",
                        "the revision inventory is incomplete; nothing is proven",
                    ));
                }
                // Presence is proof only once this dispatch's own cloud
                // operation finished successfully.
                if outcome == Outcome::Succeeded && exact(desired, found) {
                    self.settle(sequence, "created")
                } else {
                    Err(unknown())
                }
            }
            None => match outcome {
                Outcome::Failed(code) => {
                    self.settle(sequence, &failure(&code))?;
                    Err(failed())
                }
                Outcome::Succeeded | Outcome::Open => Err(unknown()),
            },
        }
    }

    // ------------------------------------------------- ITEM-011

    /// After a cancel: deletes each app this operation created (never a
    /// verified, non-app, data or archive resource), resolving unknown
    /// creates by their owner tag first. The seal requires it
    /// ([`terminal_ready`]); the caller then calls `Operations::release`.
    /// An operation withdrawn before it reserved (cancelled holding no
    /// slot) never held a guard or acted, so only its unsettled reads —
    /// which may never be redone once the anchor moves — are abandoned.
    pub(super) fn cleanup(&self, objects: &Objects, guards: &Guards) -> Result<(), ApiError> {
        let (snapshot, _) = objects.read()?;
        let held = holds(&snapshot, self.intent);
        let withdrawn = held.is_none() && snapshot.withdrawn(&self.intent.tenant_id, self.op());
        if !withdrawn
            && !matches!(
                held,
                Some(Slot::Reserved {
                    cancellation_requested: true,
                    receipt: None,
                    ..
                })
            )
        {
            return Err(conflict(
                "operation_not_cancelled",
                "cleanup runs only after a cancellation was requested",
            ));
        }
        // A cancelled retirement never removed the route (the cancel and
        // the removal are mutually exclusive), so its guard is released.
        if self.intent.kind() == Kind::Retire && !withdrawn {
            self.release_guard(guards)?;
        }
        for step in self.ops.journal(self.op())?.steps {
            if step.outcome != (StepOutcome::Uncertain {}) {
                continue;
            }
            match step.action.operation.as_str() {
                CREATE | CREATE_APP => self.resolve_create(&step)?,
                // A read with no side effect: nothing was verified.
                VERIFY => self.settle(step.sequence, "abandoned")?,
                // Reconciled by its own resumed delete below.
                DELETE_APP => {}
                // EPIC-005: an update or stop already reached an app this
                // tenant owns; it cannot be rolled back, only resolved once
                // its cloud operation is terminal.
                UPDATE_APP | STOP_APP => match self.wait(step.arm_operation.as_deref()) {
                    Outcome::Open => return Err(unknown()),
                    Outcome::Succeeded => self.settle(step.sequence, "resolved")?,
                    Outcome::Failed(code) => self.settle(step.sequence, &failure(&code))?,
                },
                // A read: nothing was proven eligible.
                ELIGIBLE => self.settle(step.sequence, "abandoned")?,
                _ => return Err(unknown()),
            }
        }
        for resource in apps(&self.ops.journal(self.op())?, CREATE_APP, &["created"]) {
            self.destructive(&resource, DELETE_APP, Verb::Delete, "deleted", |found| {
                found.is_none()
            })?;
        }
        Ok(())
    }

    /// An unknown create, resolved by the owner tag only once its recorded
    /// cloud operation is terminal (the desired configuration is not needed
    /// to know the resource is ours). While the operation may still act —
    /// running, unpollable, or never identified — it stays unknown, so
    /// nothing is deleted and the seal waits.
    fn resolve_create(&self, step: &Step) -> Result<(), ApiError> {
        let outcome = self.wait(step.arm_operation.as_deref());
        if outcome == Outcome::Open {
            return Err(unknown());
        }
        match (self.read(&step.action.resource)?, outcome) {
            (Some(found), Outcome::Succeeded)
                if found.owner.as_deref() == Some(self.owner().as_str()) =>
            {
                self.settle(step.sequence, "created")
            }
            // Ours, yet the operation failed: whether it is this
            // operation's own partial effect is unproven.
            (Some(found), _) if found.owner.as_deref() == Some(self.owner().as_str()) => {
                Err(unknown())
            }
            (Some(_), _) => self.settle(step.sequence, "conflict"),
            (None, Outcome::Failed(code)) => self.settle(step.sequence, &failure(&code)),
            (None, _) => Err(unknown()),
        }
    }

    /// One destructive action on an owned resource, settled as `done` only
    /// when its cloud operation succeeded (or the port refused it with no
    /// effect) and the readback satisfies `proven`: an apparently finished
    /// effect is no proof while the operation may still act, and a failed
    /// operation is never success. An absent resource needs no action; one
    /// owned by anyone else is never touched.
    fn destructive(
        &self,
        resource: &str,
        operation: &str,
        verb: Verb,
        done: &str,
        proven: impl Fn(Option<&Observed>) -> bool,
    ) -> Result<(), ApiError> {
        let action = self.action(resource, operation, "", true);
        match self.step(&action)? {
            Some(Step {
                outcome: StepOutcome::Settled { observed },
                ..
            }) => {
                return if observed == done || observed == "absent" {
                    Ok(())
                } else {
                    Err(failed())
                };
            }
            Some(_) => {}
            None => match self.read(resource)? {
                // Only a newly recorded step proves no executor dispatched
                // this action before the absence was read. A reconciled
                // step was recorded (and may be running) meanwhile: it
                // needs its own terminal poll below.
                None => match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                    Decision::Dispatch(n) => return self.settle(n, "absent"),
                    Decision::Reconcile(_) | Decision::Settled(_) => {}
                },
                Some(found) if found.owner.as_deref() != Some(self.owner().as_str()) => {
                    return Err(ownership_conflict());
                }
                // No fence binds the owner check just read to a new
                // delete or stop, so an adapter without one never starts
                // it (nothing is journaled). An owned app already proven
                // in the target state needs no act: as for an absent one,
                // only a newly recorded step proves that no executor
                // dispatched this action, so only then does the readback
                // settle it.
                Some(found) if !self.dispatches_new(&verb) => {
                    if !proven(Some(&found)) {
                        return Err(fence_unproven(&verb));
                    }
                    match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                        Decision::Dispatch(n) => return self.settle(n, done),
                        Decision::Reconcile(_) | Decision::Settled(_) => {}
                    }
                }
                Some(_) => {}
            },
        }
        let call = Call {
            resource: resource.to_owned(),
            owner: self.owner(),
            verb,
        };
        let (sequence, outcome, refused) = match self.dispatch(&action, call, None)? {
            // Settled by another executor in between: its outcome stands.
            Dispatched::Settled => {
                let step = self.step(&action)?.ok_or_else(state_invalid)?;
                return match step.outcome {
                    StepOutcome::Settled { observed }
                        if observed == done || observed == "absent" =>
                    {
                        Ok(())
                    }
                    StepOutcome::Settled { .. } => Err(failed()),
                    StepOutcome::Uncertain {} => Err(unknown()),
                };
            }
            Dispatched::Refused(sequence, code) => (sequence, Outcome::Failed(code), true),
            Dispatched::Pending(sequence, outcome) => (sequence, outcome, false),
        };
        let found = self.read(resource)?;
        if found
            .as_ref()
            .is_some_and(|found| found.owner.as_deref() != Some(self.owner().as_str()))
        {
            return Err(ownership_conflict());
        }
        if (refused || outcome == Outcome::Succeeded) && proven(found.as_ref()) {
            return self.settle(sequence, done);
        }
        match outcome {
            Outcome::Failed(code) => {
                self.settle(sequence, &failure(&code))?;
                Err(failed())
            }
            Outcome::Succeeded | Outcome::Open => Err(unknown()),
        }
    }

    /// ITEM-011: verifies the retirement against the tenant's sealed
    /// activation, records the plan (the receipt's route and the apps the
    /// create operation created), then reserves the slot. Every mismatch
    /// refuses `retirement_receipt_mismatch`.
    pub(super) fn reserve_retirement(&self, objects: &Objects, now: u64) -> Result<(), ApiError> {
        let Payload::Retire {
            expected_receipt, ..
        } = &self.intent.payload
        else {
            return Err(invalid("not a retirement"));
        };
        let action = Action {
            resource: PLAN.to_owned(),
            operation: VERIFY.to_owned(),
            request_digest: expected_receipt.clone(),
            destructive: false,
        };
        if !matches!(
            self.step(&action)?,
            Some(Step {
                outcome: StepOutcome::Settled { .. },
                ..
            })
        ) {
            let plan = self.verify_receipt(objects, expected_receipt)?;
            match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                Decision::Dispatch(n) | Decision::Reconcile(n) => self.settle(n, &plan)?,
                Decision::Settled(_) => {}
            }
        }
        self.reserve_planned(objects, retirement_mismatch, now)
    }

    fn verify_receipt(&self, objects: &Objects, expected: &str) -> Result<String, ApiError> {
        let mismatch = retirement_mismatch;
        let anchor = self.anchor(objects, mismatch)?;
        if super::admin::receipt_digest(&anchor.receipt) != expected {
            return Err(mismatch());
        }
        // Every app the tenant owns, the reader's included, is stopped.
        let planned = anchor.planned();
        Ok([anchor.operation_id, planned]
            .into_iter()
            .chain(anchor.apps.into_iter().map(|app| app.name))
            .collect::<Vec<_>>()
            .join(" "))
    }

    /// The tenant's latest sealed receipt: the slot's released operation
    /// when it succeeded, or, after a cancelled retirement or reader change
    /// (neither changed the route), exactly one hop back through its
    /// verified plan to the receipt it verified. The published route must
    /// be that receipt's. Also returns the apps the tenant owns: those the
    /// anchor's own plan names plus the readers it created, or, for the
    /// create, the apps it created. Anything else refuses `mismatch`.
    fn anchor(&self, objects: &Objects, mismatch: fn() -> ApiError) -> Result<Anchor, ApiError> {
        anchor_of(self.ops, self.intent, objects, mismatch)
    }

    /// Reserves the slot for this operation's settled plan (its first two
    /// words: the anchoring operation and its route). The plan must still
    /// be the tenant's anchor, and the reservation CAS itself requires the
    /// slot still released by the operation this check read and the route
    /// unchanged, so a stale plan (another change sealed or cancelled since,
    /// even with the same route) takes no slot: `mismatch`. A same-operation
    /// retry that already holds the slot succeeds only when the slot was
    /// reserved against this plan's route; a slot this operation holds
    /// without that binding (state persisted by an earlier build's planless
    /// admin reservation) is refused, never adopted. Such a slot taken at
    /// the same route after a newer receipt is indistinguishable, since a
    /// reserved slot records no predecessor (documented limitation).
    fn reserve_planned(
        &self,
        objects: &Objects,
        mismatch: fn() -> ApiError,
        now: u64,
    ) -> Result<(), ApiError> {
        let Some((anchor, route)) = planned_anchor(self.ops, self.intent, objects, mismatch)?
        else {
            return Ok(());
        };
        let (op, digest) = &anchor.released;
        reserve_after(self.ops, objects, self.intent, (op, digest), &route, now).map_err(|error| {
            if error.code == "lifecycle_anchor_changed" {
                mismatch()
            } else {
                error
            }
        })
    }

    /// ITEM-011: holds the target's lifecycle guard (no writer claim or
    /// failover from here on; it stays held), removes exactly the verified
    /// route, stops each created app with a readback proof that no revision
    /// is active, then seals `retired` and releases the slot. Resumable at
    /// every boundary; an unknown stop prevents completion.
    pub(super) fn retire(
        &self,
        objects: &Objects,
        guards: &Guards,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        if self.ops.terminal(self.op())?.is_some() {
            return self.ops.release(objects, self.intent, now);
        }
        let journal = self.ops.journal(self.op())?;
        let unverified = || {
            conflict(
                "retirement_unverified",
                "the retirement was not verified and reserved; reserve it first",
            )
        };
        let plan = plan(&journal).ok_or_else(unverified)?;
        let mut words = plan.split(' ').skip(1);
        let route = words.next().ok_or_else(state_invalid)?.to_owned();
        let planned: Vec<String> = words.map(str::to_owned).collect();
        // Unsealed, so it never released a slot: one it does not hold now
        // it never reserved (or was withdrawn, EPIC-005) and must not act.
        if holds(&objects.read()?.0, self.intent).is_none() {
            return Err(unverified());
        }
        if self.cancelled_before_removal(objects)? {
            self.release_guard(guards)?;
            return Err(operation_cancelled());
        }
        // A needed new stop the adapter cannot dispatch is refused before
        // the guard is held or the route removed (nothing changes).
        self.stops_admissible(planned.iter().map(String::as_str))?;
        self.hold_guard(guards)?;
        let removed = lifecycle_cas(
            objects,
            now,
            |snapshot| {
                snapshot.record_for(&self.intent.tenant_id).is_none()
                    && holds(snapshot, self.intent).is_some()
            },
            |current| current.retire_route(&self.intent.tenant_id, self.op(), &route),
        );
        if let Err(error) = removed {
            // The cancellation won the race after the hold: nothing was
            // removed, so this operation's guard must not stay held.
            if self.cancelled_before_removal(objects)? {
                self.release_guard(guards)?;
            }
            return Err(error);
        }
        for app in &planned {
            self.destructive(app, STOP_APP, Verb::Stop, "stopped", stopped)?;
        }
        self.ops.release(objects, self.intent, now)
    }

    /// A cancellation was requested and the route is still there (a
    /// removal and a cancel are mutually exclusive in the control state).
    fn cancelled_before_removal(&self, objects: &Objects) -> Result<bool, ApiError> {
        let (snapshot, _) = objects.read()?;
        Ok(matches!(
            holds(&snapshot, self.intent),
            Some(Slot::Reserved {
                cancellation_requested: true,
                ..
            })
        ) && snapshot.record_for(&self.intent.tenant_id).is_some())
    }

    fn guard_action(&self, operation: &str) -> Action {
        self.action(GUARD, operation, &self.intent.tenant_id, false)
    }

    /// Holds the lifecycle guard, journaled first so that a cancel always
    /// knows to reconcile it. Before any guard write, the hold step durably
    /// binds (first writer wins, [`Operations::observe`]) the one guard
    /// version it may replace: absence or a released guard. Every executor
    /// and retry reuses that binding and never refreshes it, so a hold
    /// paused across a cancellation cannot acquire a successor's version;
    /// a cancellation that finds the hold unbound binds [`GUARD_FENCED`]
    /// instead, so that no guard write can ever follow.
    fn hold_guard(&self, guards: &Guards) -> Result<(), ApiError> {
        let action = self.guard_action(HOLD);
        let sequence = match self.step(&action)? {
            Some(Step {
                outcome: StepOutcome::Settled { observed },
                ..
            }) => return held(&observed),
            _ => match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                Decision::Dispatch(n) | Decision::Reconcile(n) => n,
                Decision::Settled(_) => {
                    return match self.step(&action)?.map(|step| step.outcome) {
                        Some(StepOutcome::Settled { observed }) => held(&observed),
                        _ => Err(state_invalid()),
                    };
                }
            },
        };
        let bound = match self.step(&action)?.and_then(|step| step.arm_operation) {
            Some(bound) => bound,
            None => {
                let bound = match guards.version()? {
                    None => GUARD_ABSENT.to_owned(),
                    Some((current, _))
                        if current.state != guard::State::Released
                            && current.operation_id != self.op() =>
                    {
                        return Err(conflict(
                            "lifecycle_guard_held",
                            "another operation holds this target's lifecycle guard",
                        ));
                    }
                    Some((_, etag)) => format!("{GUARD_VERSION}{etag}"),
                };
                // A different binding (another executor's, or the fence)
                // refuses `step_conflict`; a retry then reads it.
                self.ops
                    .observe_fenced(self.op(), &self.fence, sequence, &bound)?;
                bound
            }
        };
        let version = match bound.as_str() {
            GUARD_FENCED => return Err(operation_cancelled()),
            GUARD_ABSENT => None,
            bound => Some(
                bound
                    .strip_prefix(GUARD_VERSION)
                    .ok_or_else(state_invalid)?,
            ),
        };
        guards.hold_bound(&self.intent.tenant_id, self.op(), version)?;
        self.settle(sequence, "held")
    }

    /// After a cancellation won: fences this operation's guard and journals
    /// the release the seal requires ([`terminal_ready`]). An unbound hold
    /// is bound to [`GUARD_FENCED`] first, so no executor can write it any
    /// more; a bound one is fenced over its bound version
    /// ([`Guards::fence`]), so a hold whose outcome is still unknown can no
    /// longer land afterwards. Until that is proven the hold stays
    /// unresolved and the seal is refused. Idempotent; a no-op without a
    /// journaled hold.
    fn release_guard(&self, guards: &Guards) -> Result<(), ApiError> {
        let action = self.guard_action(HOLD);
        let Some(mut hold) = self.step(&action)? else {
            return Ok(());
        };
        if hold.arm_operation.is_none() {
            self.ops
                .observe_fenced(self.op(), &self.fence, hold.sequence, GUARD_FENCED)?;
            hold = self.step(&action)?.ok_or_else(state_invalid)?;
        }
        let tenant = &self.intent.tenant_id;
        match hold.arm_operation.as_deref().ok_or_else(state_invalid)? {
            GUARD_FENCED => {}
            GUARD_ABSENT => guards.fence(tenant, self.op(), None)?,
            bound => {
                let version = bound
                    .strip_prefix(GUARD_VERSION)
                    .ok_or_else(state_invalid)?;
                guards.fence(tenant, self.op(), Some(version))?;
            }
        }
        if hold.outcome == (StepOutcome::Uncertain {}) {
            self.settle(hold.sequence, "released")?;
        }
        let action = self.guard_action(RELEASE);
        if let Some(Step {
            outcome: StepOutcome::Settled { .. },
            ..
        }) = self.step(&action)?
        {
            return Ok(());
        }
        match self.ops.record_fenced(self.op(), &self.fence, &action)? {
            Decision::Dispatch(n) | Decision::Reconcile(n) => self.settle(n, "released"),
            Decision::Settled(_) => Ok(()),
        }
    }
}

// ------------------------------------------------- EPIC-005 ITEM-012/013

/// The read-only checks of `Driver::reserve_readers` before it records its
/// plan: the change is a reader change, unsealed, writer-only, and names
/// exactly one valid endpoint when present (none when absent). `None` when
/// its plan check already settled; otherwise the tenant's current anchor
/// (`readers_unanchored`), the published or withdrawn endpoint
/// (`reader_endpoint_changed`) and the plan to record. Needs no claim and
/// writes nothing.
fn reader_plan(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    endpoint: Option<&str>,
) -> Result<Option<(Action, String)>, ApiError> {
    let Payload::SetReaders { fleet, .. } = &intent.payload else {
        return Err(invalid("not a reader change"));
    };
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    match (fleet, endpoint) {
        (Fleet::Present { read_routing, .. }, _)
            if *read_routing != control_state::ReadRouting::WriterOnly =>
        {
            return Err(routing_unqualified());
        }
        (Fleet::Present { .. }, Some(endpoint)) if endpoint_valid(endpoint) => {}
        (Fleet::Absent {}, None) => {}
        _ => {
            return Err(invalid(
                "a reader fleet needs exactly one valid endpoint; removing it takes none",
            ));
        }
    }
    let action = Action {
        resource: PLAN.to_owned(),
        operation: VERIFY.to_owned(),
        request_digest: intent.request_digest.clone(),
        destructive: false,
    };
    if matches!(
        ops.journal(&intent.operation_id)?
            .steps
            .into_iter()
            .rev()
            .find(|step| step.action == action),
        Some(Step {
            outcome: StepOutcome::Settled { .. },
            ..
        })
    ) {
        return Ok(None);
    }
    let anchor = anchor_of(ops, intent, objects, readers_unanchored)?;
    let published = anchor
        .route
        .reader
        .as_deref()
        .or(anchor.withdrawn.as_deref());
    if let (Some(endpoint), Some(current)) = (endpoint, published)
        && endpoint != current
    {
        return Err(conflict(
            "reader_endpoint_changed",
            "the reader endpoint differs from the published (or withdrawn) one; remove the readers first",
        ));
    }
    let mut target = anchor.route.clone();
    target.reader = endpoint.map(str::to_owned);
    let plan = [
        anchor.operation_id.clone(),
        anchor.planned(),
        format!("{TARGET}{}", control_state::route_digest(&target)),
        format!("{ENDPOINT}{}", endpoint.unwrap_or(NO_ENDPOINT)),
    ]
    .into_iter()
    .chain(anchor.apps.into_iter().map(|app| {
        if app.reader {
            format!("{READER}{}", app.name)
        } else {
            app.name
        }
    }))
    .collect::<Vec<_>>()
    .join(" ");
    Ok(Some((action, plan)))
}

/// ITEM-013 prerequisite (offline): the anchor/plan checks a worker can run
/// before `Driver::new` claims a reader change, so a change
/// `reserve_readers` would refuse on its anchor or plan is refused without a
/// claim, a record or an ARM call. It mirrors `reserve_readers` with the
/// same refusals: an unplanned change is checked as its plan would be; a
/// planned one, by the read-only part of its reservation (`planned_anchor`).
/// A pass is not a reservation or a proof against races: the anchor can
/// move between this read and the claim, and the driver's own checks and
/// the reservation CAS still decide. No production caller uses it yet.
pub(super) fn readers_precheck(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    endpoint: Option<&str>,
) -> Result<(), ApiError> {
    if reader_plan(ops, objects, intent, endpoint)?.is_none() {
        planned_readers_disjoint(ops, intent)?;
        planned_anchor(ops, intent, objects, readers_unanchored)?;
    }
    Ok(())
}

/// ITEM-022: the reader plan a worker checked before its claim, with the
/// writer and reader app IDs it must keep disjoint.
#[derive(PartialEq, Eq)]
pub(super) struct PlannedApps {
    /// The exact plan: `Driver::reserve_readers_checked` reserves against
    /// it or refuses; it never replans.
    pub(super) plan: String,
    pub(super) writers: Vec<String>,
    pub(super) readers: Vec<String>,
    pub(super) installed: Option<InstalledWriter>,
}

#[derive(PartialEq, Eq)]
pub(super) struct InstalledWriter {
    pub(super) create: String,
    pub(super) projected_sha256: String,
    terminal_digest: String,
    delivery_digest: String,
    successor: Option<seed::custody::first_writer::Installed>,
}

impl InstalledWriter {
    pub(super) fn admit_reader(
        &self,
        admission: Option<(reader_inputs::CredentialEnrollment<'_>, u64)>,
        body: &Value,
    ) -> Result<(), ApiError> {
        match (&self.successor, admission) {
            (Some(activated), Some((proof, bytes))) => activated.admit_reader(proof, body, bytes),
            (None, None) => Ok(()),
            _ => Err(readers_unanchored()),
        }
    }

    pub(super) fn check_enrollment(
        &self,
        enrollment: Option<reader_inputs::CredentialEnrollment<'_>>,
    ) -> Result<(), ApiError> {
        match (&self.successor, enrollment) {
            (Some(activated), Some(proof)) => activated.check_enrollment(proof).map(|_| ()),
            (None, None) => Ok(()),
            _ => Err(readers_unanchored()),
        }
    }
}

/// ITEM-022 worker prerequisite (read-only): the plan a reader change
/// reserves against and the app IDs it names: its persisted plan when it
/// has one, else the plan `reserve_readers` would record from the tenant's
/// current anchor. A worker matches its caller's writer anchors and the
/// profile's reader app against them before it claims, then binds its
/// reservation to this exact plan (`reserve_readers_checked`). Needs no
/// claim and writes nothing.
pub(super) fn reader_apps(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    endpoint: Option<&str>,
) -> Result<PlannedApps, ApiError> {
    reader_apps_with_enrollment(ops, objects, intent, endpoint, None)
}

pub(super) fn reader_apps_with_enrollment(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    endpoint: Option<&str>,
    enrollment: Option<reader_inputs::CredentialEnrollment<'_>>,
) -> Result<PlannedApps, ApiError> {
    let planned = match reader_plan(ops, objects, intent, endpoint)? {
        Some((_, planned)) => Some(planned),
        None => plan(&ops.journal(&intent.operation_id)?).map(str::to_owned),
    }
    .ok_or_else(readers_unverified)?;
    let parsed = ReaderPlan::parse(&planned).ok_or_else(readers_unverified)?;
    if parsed.endpoint.as_deref() != endpoint {
        return Err(readers_unverified());
    }
    let (readers, mut writers): (Vec<App>, Vec<App>) =
        parsed.apps.into_iter().partition(|app| app.reader);
    // The serialized app list also grants retirement authority. Keep the
    // independently delivered writer out of it, even across reader changes.
    // Reconstruct its identity for the worker on every attempt instead.
    let installed = if writers.is_empty() && endpoint.is_some() {
        let (writer, installed) =
            installed_reader_anchor(ops, objects, intent, &planned, enrollment)?;
        if readers
            .iter()
            .any(|app| app.name.eq_ignore_ascii_case(&writer))
        {
            return Err(reader_aliases_writer());
        }
        writers.push(App {
            name: writer,
            reader: false,
        });
        Some(installed)
    } else {
        None
    };
    let names = |apps: Vec<App>| apps.into_iter().map(|app| app.name).collect();
    Ok(PlannedApps {
        plan: planned,
        writers: names(writers),
        readers: names(readers),
        installed,
    })
}

fn installed_route(
    snapshot: &Snapshot,
    create: &Intent,
    receipt: &Receipt,
    name: &str,
) -> Option<Route> {
    // A reader change may only have added, replaced or withdrawn the
    // endpoint. Everything else must still be the sealed create's route.
    let mut route = snapshot.record_for(&create.tenant_id)?.clone();
    route.reader = None;
    (is_bound_app_name(&create.operation_id, name)
        && receipt.operation_id == create.operation_id
        && receipt.request_digest == create.request_digest
        && receipt.route_digest == control_state::route_digest(&route)
        && writer_only(&route, create, receipt.lineage, receipt.epoch)
        && route.audience == seed::custody::runtime::audience(&create.tenant_id)
        && route
            .writer
            .strip_prefix("https://")
            .and_then(|fqdn| Served::internal_fqdn(name, fqdn))
            .is_some())
    .then_some(route)
}

pub(super) fn application_unavailable() -> ApiError {
    conflict(
        "application_key_unavailable",
        "an application key requires the original administrator and a released, activated encrypted writer",
    )
}

/// Bind the latest release (possibly a reader change) to the original
/// writer installation, using the exact snapshot the caller will CAS.
pub(super) fn application_writer(
    ops: &Operations,
    snapshot: &Snapshot,
    create: &Intent,
    receipt: &Receipt,
) -> Result<(), ApiError> {
    let tenant = &create.tenant_id;
    snapshot.admit(tenant)?;
    let anchor = anchor_in(ops, create, snapshot, application_unavailable)?;
    if anchor.operation_id != create.operation_id {
        let reader = ops.load(&anchor.operation_id)?.intent;
        if reader.kind() != Kind::SetReaders
            || reader.tenant_id != *tenant
            || anchor.receipt.operation_id != reader.operation_id
            || anchor.receipt.request_digest != reader.request_digest
            || anchor.receipt.lineage != receipt.lineage
            || anchor.receipt.epoch != receipt.epoch
        {
            return Err(application_unavailable());
        }
    } else if anchor.receipt != *receipt {
        return Err(application_unavailable());
    }
    let writer = ops
        .binding(&create.operation_id)?
        .ok_or_else(application_unavailable)?
        .target
        .app_resource_id;
    let Some((resource_id::Type::ContainerApp, name)) = resource_id::parse(&writer) else {
        return Err(application_unavailable());
    };
    if snapshot.writer_profile(tenant) != Some(authority::WriterProfile::DisposableV1)
        || installed_route(snapshot, create, receipt, name).is_none()
    {
        return Err(application_unavailable());
    }
    seed::custody::first_writer::Installed::load(ops, create, receipt, &writer)?;
    Ok(())
}

fn installed_reader_anchor(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    planned: &str,
    enrollment: Option<reader_inputs::CredentialEnrollment<'_>>,
) -> Result<(String, InstalledWriter), ApiError> {
    use seed::custody::{delivery, first_writer};
    let binding = archive_target::for_reader(ops, intent)?;
    let op = &binding.create_operation;
    let [writer] = binding.writer_apps.as_slice() else {
        return Err(readers_unanchored());
    };
    let Some((resource_id::Type::ContainerApp, name)) = resource_id::parse(writer) else {
        return Err(readers_unanchored());
    };
    let (terminal, digest) = ops.read_terminal(op)?.ok_or_else(readers_unanchored)?;
    let TerminalOutcome::Succeeded { receipt } = terminal.outcome else {
        return Err(readers_unanchored());
    };
    let create = ops.load(op)?.intent;
    let anchor = planned.split(' ').next().ok_or_else(readers_unanchored)?;
    if anchor != op {
        if !is_hex(anchor, 32) {
            return Err(readers_unanchored());
        }
        let previous = ops.load(anchor)?.intent;
        let previous_terminal = ops.terminal(anchor)?.ok_or_else(readers_unanchored)?;
        if previous.kind() != Kind::SetReaders
            || previous.tenant_id != intent.tenant_id
            || previous_terminal.tenant_id != intent.tenant_id
            || previous_terminal.request_digest != previous.request_digest
            || !matches!(previous_terminal.outcome, TerminalOutcome::Succeeded { receipt: ref prior }
                if prior.operation_id == anchor && prior.request_digest == previous.request_digest
                    && prior.lineage == receipt.lineage && prior.epoch == receipt.epoch)
        {
            return Err(readers_unanchored());
        }
    }
    let (snapshot, _) = objects.read()?;
    if create.tenant_id != intent.tenant_id
        || create.request_digest != binding.create_request_digest
        || terminal.tenant_id != intent.tenant_id
        || terminal.request_digest != binding.create_request_digest
    {
        return Err(readers_unanchored());
    }
    let mut route =
        installed_route(&snapshot, &create, &receipt, name).ok_or_else(readers_unanchored)?;
    let (projected_sha256, delivery_digest, successor) =
        match snapshot.writer_profile(&intent.tenant_id) {
            Some(authority::WriterProfile::DisposableV1) => {
                let saved = first_writer::Installed::load(ops, &create, &receipt, writer)?;
                (
                    saved.projected_sha256().to_owned(),
                    receipt.proof_digest,
                    Some(saved),
                )
            }
            None => {
                let handoff = seed::Handoff::for_operations(ops)?;
                let provenance = delivery::provenance(ops, &handoff, op, writer)?
                    .ok_or_else(delivery::install_unproven)?;
                if !provenance.settled_install || provenance.seed.lineage != receipt.lineage {
                    return Err(delivery::install_unproven());
                }
                (
                    provenance.projected_sha256,
                    provenance.delivery_digest,
                    None,
                )
            }
        };
    let change = ReaderPlan::parse(planned).ok_or_else(readers_unanchored)?;
    if let Some(reader) = change.readers().next() {
        let loaded = ops.load(&intent.operation_id)?;
        if loaded.intent != *intent {
            return Err(readers_unanchored());
        }
        let verified = match (&successor, enrollment) {
            (Some(activated), Some(proof)) => {
                proof.verified.reverify(proof.port)?;
                activated.check_enrollment(proof)?;
                Some(proof.verified)
            }
            (None, None) => None,
            _ => return Err(readers_unanchored()),
        };
        let (desired, original) = reader_inputs::resolve_scale(ops, &loaded, &binding, verified)?;
        if desired.reader.resource != reader
            || change.endpoint.as_ref() != Some(&desired.endpoint)
            || desired.audience != route.audience
            || change.readers().count() != 1
        {
            return Err(readers_unanchored());
        }
        route.reader = Some(desired.endpoint);
        if change.target != control_state::route_digest(&route) {
            return Err(readers_unanchored());
        }
        verify_reader_creation(ops, &original, &route)?;
    }
    Ok((
        writer.clone(),
        InstalledWriter {
            create: op.clone(),
            projected_sha256,
            terminal_digest: digest,
            delivery_digest,
            successor,
        },
    ))
}

fn verify_reader_creation(
    ops: &Operations,
    original: &reader_inputs::Resolved,
    route: &Route,
) -> Result<(), ApiError> {
    let id = original
        .reader_create_operation
        .as_deref()
        .ok_or_else(readers_unanchored)?;
    let intent = ops.load(id)?.intent;
    let terminal = ops.terminal(id)?.ok_or_else(readers_unanchored)?;
    let TerminalOutcome::Succeeded { receipt } = terminal.outcome else {
        return Err(readers_unanchored());
    };
    let journal = ops.journal(id)?;
    let planned = plan(&journal)
        .and_then(ReaderPlan::parse)
        .ok_or_else(readers_unanchored)?;
    let action = keyed(
        &intent,
        &original.reader.resource,
        CREATE_APP,
        &original.reader.config_digest,
        false,
    );
    let mut creates = journal
        .steps
        .iter()
        .filter(|step| step.action.operation == CREATE_APP);
    let target = control_state::route_digest(route);
    if intent.tenant_id != route.tenant
        || terminal.tenant_id != route.tenant
        || terminal.request_digest != intent.request_digest
        || receipt.operation_id != id
        || receipt.request_digest != intent.request_digest
        || receipt.route_digest != target
        || receipt.lineage != route.lineage
        || Some(receipt.epoch) != route.epoch
        || receipt.proof_digest != sha256_hex(format!("readers\0{id}\0{target}").as_bytes())
        || !journal.closed
        || planned.target != target
        || planned.endpoint != route.reader
        || planned.readers().next().is_some()
        || !matches!(creates.next(), Some(step) if step.action == action && matches!(&step.outcome, StepOutcome::Settled { observed } if observed == "created"))
        || creates.next().is_some()
    {
        return Err(readers_unanchored());
    }
    Ok(())
}

fn reader_anchor_changed() -> ApiError {
    conflict(
        "reader_anchor_changed",
        "the tenant's reader anchor or plan changed after it was checked; nothing was planned or reserved against the new one",
    )
}

/// ITEM-022: every observed replica is still within its staleness bound
/// now: its observed age advanced by the local monotonic time elapsed since
/// `at` (read no later than the observation was acquired), subtracted at
/// full resolution and rounded up to whole milliseconds, so no latency is
/// ever rounded away. Equal to the bound passes only with no elapsed time
/// beyond it; an age that overflows is ineligible. An unreadable clock, or
/// one that ran backwards, fails closed (`fleet_clock_unavailable`): the
/// age is then unproven.
fn within_bounds(replicas: &[ReplicaStatus], at: Option<Duration>) -> Result<(), ApiError> {
    let elapsed = at
        .zip(monotonic())
        .and_then(|(at, now)| now.checked_sub(at))
        .ok_or_else(|| {
            conflict(
                "fleet_clock_unavailable",
                "the local monotonic clock is unreadable or ran backwards; the observation's age is unproven",
            )
        })?;
    let elapsed = u64::try_from(elapsed.as_nanos().div_ceil(1_000_000)).ok();
    if replicas.iter().any(|r| {
        elapsed
            .and_then(|elapsed| r.age_ms.checked_add(elapsed))
            .is_none_or(|age| age > r.bound_ms)
    }) {
        return Err(replica_ineligible());
    }
    Ok(())
}

fn replica_ineligible() -> ApiError {
    conflict(
        "replica_ineligible",
        "a reader replica is not bound to the writer's head, lineage, binding and epoch within its staleness bound",
    )
}

/// ITEM-022: the local monotonic clock (never wall time) at full
/// resolution, used to age fleet observations and evidence leases from
/// before acquisition. `None` when it cannot be read.
#[cfg(not(test))]
fn monotonic() -> Option<Duration> {
    crate::server::freshness_clock::now()
}

#[cfg(test)]
thread_local! {
    /// Tests' monotonic clock: it moves only when a test moves it.
    static CLOCK: std::cell::Cell<Option<std::time::Duration>> =
        const { std::cell::Cell::new(Some(std::time::Duration::ZERO)) };
}

#[cfg(test)]
fn monotonic() -> Option<Duration> {
    CLOCK.get()
}

/// Sets this test thread's monotonic clock to `ms` (`None`: unreadable).
#[cfg(test)]
pub(super) fn set_clock_for_test(ms: Option<u64>) {
    CLOCK.set(ms.map(std::time::Duration::from_millis));
}

/// Advances this test thread's monotonic clock by `ms`.
#[cfg(test)]
pub(super) fn advance_clock_for_test(ms: u64) {
    advance_clock_by_for_test(std::time::Duration::from_millis(ms));
}

/// Advances this test thread's monotonic clock by `by` (unreadable once
/// it would overflow).
#[cfg(test)]
pub(super) fn advance_clock_by_for_test(by: std::time::Duration) {
    CLOCK.set(CLOCK.get().and_then(|now| now.checked_add(by)));
}
/// Where `apply_readers` gets the fleet observation its eligibility proof
/// judges: one the caller already holds, or one `After` acquires for the
/// reader app only once the app runs its desired configuration (after its
/// create or update), immediately before the proof.
#[derive(Clone, Copy)]
enum Observe<'o> {
    Given(Option<&'o FleetObservation>),
    After(&'o dyn Fn(&str) -> Result<FleetObservation, ApiError>),
}

/// ITEM-013: a persisted reader plan whose `reader=` app names one of its
/// own writer apps (ASCII case-insensitively) is refused
/// (`reader_app_mismatch`) before it is prechecked or reserved, as
/// `set_readers` refuses it. Reader-only: `planned_anchor` (shared with
/// retirement) is unchanged. A missing or unparsable plan is left to the
/// existing checks. Reads the journal only.
fn planned_readers_disjoint(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    let journal = ops.journal(&intent.operation_id)?;
    match plan(&journal).and_then(ReaderPlan::parse) {
        Some(plan) => readers_disjoint(&plan.apps),
        None => Ok(()),
    }
}

/// ITEM-013 prerequisite (offline): the container app IDs an adapter for
/// this reader removal may stop with no body (`ArmClient::with_stop_only`):
/// exactly the `reader=` apps of its persisted plan, the same list
/// `set_readers` stops. A plan whose reader app names one of its own
/// writer apps (ASCII case-insensitively) is refused
/// (`reader_app_mismatch`), as `set_readers` refuses it. It only reads the
/// journal. It does
/// not recheck the anchor (`readers_precheck` and the reservation CAS do),
/// claim, record or call ARM; the adapter still validates the IDs and the
/// live owner tag. No production caller uses it yet.
pub(super) fn removal_stop_ids(ops: &Operations, intent: &Intent) -> Result<Vec<String>, ApiError> {
    if !matches!(
        &intent.payload,
        Payload::SetReaders {
            fleet: Fleet::Absent {},
            ..
        }
    ) {
        return Err(invalid("not a reader removal"));
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let journal = ops.journal(&intent.operation_id)?;
    let plan = plan(&journal)
        .and_then(ReaderPlan::parse)
        .ok_or_else(readers_unverified)?;
    readers_disjoint(&plan.apps)?;
    Ok(plan.readers().map(str::to_owned).collect())
}

impl Driver<'_> {
    /// ITEM-012/013: verifies a reader change against the tenant's latest
    /// sealed receipt and plans it (the anchor, its route, the route this
    /// change publishes, the endpoint and every app the tenant owns), then
    /// reserves the slot. Reader routing, a moved endpoint and a route no
    /// sealed lifecycle operation published are refused before any record.
    pub(super) fn reserve_readers(
        &self,
        objects: &Objects,
        endpoint: Option<&str>,
        now: u64,
    ) -> Result<(), ApiError> {
        self.reserve_readers_as(objects, endpoint, None, now)
    }

    /// ITEM-022: `reserve_readers` bound to the exact plan `checked` a
    /// worker checked before its claim (`reader_apps`). If the tenant's
    /// anchor moved meanwhile (or another plan was recorded), it refuses
    /// `reader_anchor_changed` before recording a plan or reserving: it
    /// never replans. A move after its plan is recorded is refused by the
    /// reservation's anchor CAS, as for `reserve_readers`. The claim stands
    /// either way.
    pub(super) fn reserve_readers_checked(
        &self,
        objects: &Objects,
        endpoint: Option<&str>,
        checked: &PlannedApps,
        now: u64,
    ) -> Result<(), ApiError> {
        self.reserve_readers_as(objects, endpoint, Some(checked), now)
    }

    fn reserve_readers_as(
        &self,
        objects: &Objects,
        endpoint: Option<&str>,
        checked: Option<&PlannedApps>,
        now: u64,
    ) -> Result<(), ApiError> {
        if let Some((action, planned)) = reader_plan(self.ops, objects, self.intent, endpoint)? {
            if checked.is_some_and(|checked| checked.plan != planned) {
                return Err(reader_anchor_changed());
            }
            match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                Decision::Dispatch(n) | Decision::Reconcile(n) => self.settle(n, &planned)?,
                Decision::Settled(_) => {}
            }
        }
        // The plan persisted for the change (whoever settled it: a
        // same-attempt executor may have settled another one after the
        // lookup above) is immutable once settled: reserve only against
        // the one checked.
        if let Some(checked) = checked {
            if plan(&self.ops.journal(self.op())?) != Some(&checked.plan) {
                return Err(reader_anchor_changed());
            }
            if checked.installed.is_some()
                && reader_apps_with_enrollment(
                    self.ops,
                    objects,
                    self.intent,
                    endpoint,
                    self.reader_admission.map(|(proof, _)| proof),
                )? != *checked
            {
                return Err(reader_anchor_changed());
            }
        }
        planned_readers_disjoint(self.ops, self.intent)?;
        self.reserve_planned(objects, readers_unanchored, now)
    }

    /// ITEM-012/013: applies the reserved reader change, then seals and
    /// releases it. Present: creates (or, when the tenant already owns one,
    /// withdraws the endpoint and then updates in place; from the
    /// withdrawal on the change cannot be cancelled) exactly one private
    /// reader app, proves the
    /// observed fleet eligible, and only then publishes the endpoint with
    /// the receipt. Absent: unpublishes the endpoint first (from here on the
    /// change cannot be cancelled), proves every reader app stopped, then
    /// publishes the receipt. Every proof is required on every call that
    /// may need it: none is a default. A same-attempt executor that sealed
    /// the change meanwhile returns its outcome.
    pub(super) fn set_readers(
        &self,
        objects: &Objects,
        profile: Option<&Preflighted>,
        scope: Option<&PinScope>,
        observed: Option<&FleetObservation>,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        self.seal_readers(objects, profile, scope, Observe::Given(observed), now)
    }

    /// ITEM-022: `set_readers` with the fleet observation acquired by
    /// `observe` (given the reader app's ID) only after the reader app's
    /// create or update took effect and was read back, immediately before
    /// the eligibility proof, so the proof never judges a fleet observed
    /// before the change. `observe` is not called when nothing is left to
    /// prove (the change is sealed, or its receipt is held) or an earlier
    /// step refuses; its error refuses publication like a missing
    /// observation, with the journal and route left as they are.
    pub(super) fn set_readers_observing(
        &self,
        objects: &Objects,
        profile: Option<&Preflighted>,
        scope: Option<&PinScope>,
        observe: &dyn Fn(&str) -> Result<FleetObservation, ApiError>,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        self.seal_readers(objects, profile, scope, Observe::After(observe), now)
    }

    fn seal_readers(
        &self,
        objects: &Objects,
        profile: Option<&Preflighted>,
        scope: Option<&PinScope>,
        observe: Observe<'_>,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        match self.apply_readers(objects, profile, scope, observe, now) {
            Ok(()) => self.ops.release(objects, self.intent, now),
            Err(error) => match self.ops.terminal(self.op())? {
                Some(_) => self.ops.release(objects, self.intent, now),
                None => Err(error),
            },
        }
    }

    fn apply_readers(
        &self,
        objects: &Objects,
        profile: Option<&Preflighted>,
        scope: Option<&PinScope>,
        observe: Observe<'_>,
        now: u64,
    ) -> Result<(), ApiError> {
        // A given observation was acquired before this call: its age
        // advances at least by everything this call reads.
        let entered = monotonic();
        let Payload::SetReaders { fleet, .. } = &self.intent.payload else {
            return Err(invalid("not a reader change"));
        };
        if self.ops.terminal(self.op())?.is_some() {
            return Ok(());
        }
        let (snapshot, _) = objects.read()?;
        if matches!(
            holds(&snapshot, self.intent),
            Some(Slot::Reserved {
                receipt: Some(_),
                ..
            })
        ) {
            return Ok(());
        }
        let journal = self.ops.journal(self.op())?;
        let raw_plan = plan(&journal).ok_or_else(readers_unverified)?;
        let plan = ReaderPlan::parse(raw_plan).ok_or_else(readers_unverified)?;
        // Before any withdrawal, publication or ARM call.
        readers_disjoint(&plan.apps)?;
        let proof = sha256_hex(format!("readers\0{}\0{}", self.op(), plan.target).as_bytes());
        let publish = |reader: Option<&str>, proof: Option<&str>| {
            publish_readers(
                self.ops,
                objects,
                self.intent,
                &plan.planned,
                &plan.target,
                reader,
                proof,
                now,
            )
        };
        match fleet {
            Fleet::Present {
                read_routing,
                min_replicas,
                max_replicas,
                ..
            } => {
                if *read_routing != control_state::ReadRouting::WriterOnly {
                    return Err(routing_unqualified());
                }
                let scope = scope.ok_or_else(pin_scope_unproven)?;
                scope.check(self.intent, &self.fence)?;
                scope.check_route(
                    snapshot
                        .record_for(&self.intent.tenant_id)
                        .ok_or_else(state_invalid)?,
                )?;
                let profile = profile.ok_or_else(|| {
                    conflict(
                        "profile_unsupported",
                        "no supported, qualified reader profile was preflighted (OD-006)",
                    )
                })?;
                let reader = profile.profile.reader_for(*min_replicas, *max_replicas)?;
                scope.check_app(reader)?;
                let mismatch = || {
                    conflict(
                        "reader_app_mismatch",
                        "the profile's reader app is not the tenant's reader app",
                    )
                };
                if plan
                    .apps
                    .iter()
                    .any(|app| !app.reader && app.name.eq_ignore_ascii_case(&reader.resource))
                {
                    return Err(mismatch());
                }
                let installed = if plan.apps.iter().all(|app| app.reader) {
                    let (writer, installed) = installed_reader_anchor(
                        self.ops,
                        objects,
                        self.intent,
                        raw_plan,
                        self.reader_admission.map(|(proof, _)| proof),
                    )?;
                    if writer.eq_ignore_ascii_case(&reader.resource)
                        || plan.readers().any(|app| app.eq_ignore_ascii_case(&writer))
                    {
                        return Err(mismatch());
                    }
                    Some(installed)
                } else {
                    None
                };
                // Recheck after ARM pre-reads, only for a new effect. An
                // uncertain step must remain recoverable by readback alone.
                let admit = || {
                    if let Some(installed) = &installed {
                        let body = profile
                            .profile
                            .bodies()
                            .get(&reader.resource)
                            .ok_or_else(mismatch)?;
                        installed.admit_reader(self.reader_admission, body)?;
                    }
                    scope.check(self.intent, &self.fence)
                };
                self.holding(objects)?;
                for desired in &profile.profile.resources {
                    if desired.ownership == Ownership::Verified {
                        self.verify(desired)?;
                        // Re-read on every call: a settled verify is skipped.
                        storage_free(&self.prerequisite(desired)?)?;
                    }
                }
                let mut existing = plan.readers();
                match existing.next() {
                    // ARM IDs compare ASCII case-insensitively: a profile
                    // naming the tenant's reader app in another case is the
                    // same app, updated in place (never created again).
                    Some(name)
                        if name.eq_ignore_ascii_case(&reader.resource)
                            && existing.next().is_none() =>
                    {
                        // ITEM-013: the endpoint leaves the route before the
                        // in-place update (a scale-in among them) can act.
                        self.update(reader, name, scope, admit, || {
                            match plan.endpoint.as_deref() {
                                Some(endpoint) => withdraw_readers(
                                    self.ops,
                                    objects,
                                    self.intent,
                                    &plan.planned,
                                    endpoint,
                                    now,
                                ),
                                None => Ok(()),
                            }
                        })?;
                    }
                    Some(_) => return Err(mismatch()),
                    None => self.create(reader, Some(scope), admit)?,
                }
                self.holding(objects)?;
                // A plan pins an expectation, not an observed address. The fleet
                // observation itself can outlive the readback that preceded it.
                let endpoint = plan.endpoint.as_deref().ok_or_else(readers_unverified)?;
                let confirm_origin = || {
                    if endpoint.ends_with(".azurecontainerapps.io")
                        && self
                            .arm
                            .reader_origin(&reader.resource, &self.owner())
                            .as_deref()
                            != Some(endpoint)
                    {
                        return Err(conflict(
                            "served_endpoint_unproven",
                            "the reader app and environment do not confirm the approved internal origin",
                        ));
                    }
                    Ok(())
                };
                confirm_origin()?;
                let fresh;
                let (observed, at) = match observe {
                    Observe::Given(observed) => (observed, entered),
                    Observe::After(observe) => {
                        // Read before the source is called, never after.
                        let at = monotonic();
                        fresh = observe(&reader.resource)?;
                        (Some(&fresh), at)
                    }
                };
                if let Some(observed) = observed {
                    observed.check(scope, self.intent, &self.fence)?;
                }
                self.eligible(
                    objects,
                    reader,
                    &plan.target,
                    (*min_replicas, *max_replicas),
                    (observed, at),
                )?;
                // Aged again through the eligibility reads and records and
                // through each of the publication's own reads: checked in
                // every CAS attempt as its last local step, after the
                // next snapshot's bytes are prepared, before its write.
                let replicas = observed.map_or(&[][..], |observed| &observed.replicas);
                publish_readers_validated(
                    self.ops,
                    objects,
                    self.intent,
                    (&plan.planned, &plan.target),
                    (plan.endpoint.as_deref(), Some(&proof)),
                    now,
                    || {
                        confirm_origin()?;
                        scope.check(self.intent, &self.fence)?;
                        if let Some(observed) = observed {
                            observed.current()?;
                        }
                        within_bounds(replicas, at)
                    },
                )
            }
            Fleet::Absent {} => {
                // An endpoint leaves the route before anything stops; a
                // needed new stop the adapter cannot dispatch is refused
                // before that unpublish (this refusal changes nothing).
                self.holding(objects)?;
                self.stops_admissible(plan.readers())?;
                publish(None, None)?;
                for app in plan.readers() {
                    self.removing(objects)?;
                    self.destructive(app, STOP_APP, Verb::Stop, "stopped", stopped)?;
                }
                publish(None, Some(&proof))
            }
        }
    }

    /// The operation still holds its uncancelled reservation, no receipt.
    fn holding(&self, objects: &Objects) -> Result<(), ApiError> {
        let (snapshot, _) = objects.read()?;
        match holds(&snapshot, self.intent) {
            Some(Slot::Reserved {
                cancellation_requested: false,
                receipt: None,
                ..
            }) => Ok(()),
            _ => Err(readers_not_held()),
        }
    }

    /// A removal past its unpublish: the reservation is still held (a
    /// cancel is refused once the route changed).
    fn removing(&self, objects: &Objects) -> Result<(), ApiError> {
        let (snapshot, _) = objects.read()?;
        match holds(&snapshot, self.intent) {
            Some(Slot::Reserved { receipt: None, .. }) => Ok(()),
            _ => Err(readers_not_held()),
        }
    }

    /// Updates the tenant's existing reader app in place: never one it does
    /// not own, settled only from this dispatch's successful operation and
    /// an exact readback. `withdraw` runs after the pre-dispatch checks and
    /// before every dispatch (or reconcile), so the call never acts while
    /// the reader endpoint is still published (ITEM-013), and a refused
    /// withdrawal (a cancel won, a stale route) dispatches nothing.
    ///
    /// `app` is the reader app's name in the persisted plan (equal to
    /// `desired.resource` ASCII case-insensitively): the journal action is
    /// keyed by it, so a retry whose profile recases the ID reconciles the
    /// same step instead of keying (and dispatching) another. ARM reads and
    /// the call still use the profile's ID.
    fn update(
        &self,
        desired: &Desired,
        app: &str,
        scope: &PinScope,
        admit: impl FnOnce() -> Result<(), ApiError>,
        withdraw: impl FnOnce() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let Some(action) = self.update_action(desired, app)? else {
            // Another action's outcome is unknown (possibly a newer update
            // of this reader at another configuration): never replay an
            // older settled update past it. Withdrawn first, as a dispatch
            // the journal refuses would be.
            withdraw()?;
            return Err(conflict(
                "prior_action_unknown",
                "an earlier action's outcome is unknown; reconcile it first",
            ));
        };
        let updated = |observed: &str| {
            if observed == "updated" {
                Ok(())
            } else {
                Err(failed())
            }
        };
        let step = self.step(&action)?;
        let fresh = step.is_none();
        match step {
            // A settled step (possibly journaled by code that predates the
            // withdrawal, with the endpoint still published) is not resent,
            // but the endpoint still leaves the route before the caller
            // verifies the fleet; idempotent once withdrawn.
            Some(Step {
                outcome: StepOutcome::Settled { observed },
                ..
            }) => {
                withdraw()?;
                return updated(&observed);
            }
            Some(_) => {}
            // No conditional update is proven for this adapter (see
            // `Arm::dispatches_new_updates`): refuse before the pre-read,
            // the withdrawal, the record and the dispatch: this refusal
            // journals nothing and withdraws nothing itself. The route
            // stays as earlier work left it (published, or withdrawn by an
            // earlier run of the same attempt).
            None if !self.arm.dispatches_new_updates() => {
                return Err(conflict(
                    "update_fence_unproven",
                    "the ARM adapter has no proven conditional update \
                     (If-Match/ETag fence); no update was recorded and \
                     this refusal withdrew nothing",
                ));
            }
            None => match self.read(&desired.resource)? {
                None => {
                    return Err(conflict(
                        "reader_app_missing",
                        "the tenant's reader app no longer exists",
                    ));
                }
                Some(found) if found.owner.as_deref() != Some(self.owner().as_str()) => {
                    return Err(ownership_conflict());
                }
                // Never roll a reader app that already mounts storage.
                Some(found) => {
                    storage_free(&found)?;
                    admit()?;
                }
            },
        }
        withdraw()?;
        if fresh {
            // Withdrawal is a separate control-store CAS and can take time.
            if let Some((proof, _)) = self.reader_admission {
                proof.current()?;
            }
            scope.check(self.intent, &self.fence)?;
        }
        let call = Call {
            resource: desired.resource.clone(),
            owner: self.owner(),
            verb: Verb::Update {
                config_digest: desired.config_digest.clone(),
            },
        };
        let (sequence, outcome) = match self.dispatch(&action, call, Some(scope))? {
            Dispatched::Settled => {
                return match self.step(&action)?.map(|step| step.outcome) {
                    Some(StepOutcome::Settled { observed }) => updated(&observed),
                    _ => Err(unknown()),
                };
            }
            Dispatched::Refused(sequence, code) => {
                self.settle(sequence, &failure(&code))?;
                return Err(failed());
            }
            Dispatched::Pending(sequence, outcome) => (sequence, outcome),
        };
        match outcome {
            Outcome::Succeeded => match self.read(&desired.resource)? {
                Some(found)
                    if found.owner.as_deref() == Some(self.owner().as_str())
                        && exact(desired, &found) =>
                {
                    // Left unsettled: a retry reconciles and reads again.
                    storage_free(&found)?;
                    self.settle(sequence, "updated")
                }
                _ => Err(unknown()),
            },
            Outcome::Failed(code) => {
                self.settle(sequence, &failure(&code))?;
                Err(failed())
            }
            Outcome::Open => Err(unknown()),
        }
    }

    /// The update action for reader app `app` (its plan name) at `desired`'s
    /// configuration, or `None` when another action's outcome is unknown.
    ///
    /// Only the latest relevant step is inspected, never older history: an
    /// uncertain step (at most one, the latest) is this update's own only
    /// when it is an update of some ASCII recasing of `app` keyed exactly at
    /// `desired` (reconciled); any other uncertain step, such as a newer
    /// update at another configuration or an unrelated action, yields `None`
    /// (an uncertain fleet proof is tolerated: it has no cloud effect and is
    /// reconciled by the same call). Otherwise the latest update of a
    /// recasing of `app` is replayed when keyed exactly at `desired` (a
    /// legacy step keyed by an earlier profile's casing), so no second
    /// action is created over it; else the action is keyed by `app`.
    fn update_action(&self, desired: &Desired, app: &str) -> Result<Option<Action>, ApiError> {
        let keyed =
            |resource: &str| self.action(resource, UPDATE_APP, &desired.config_digest, false);
        let ours = |action: &Action| {
            action.operation == UPDATE_APP
                && action.resource.eq_ignore_ascii_case(app)
                && *action == keyed(&action.resource)
        };
        let steps = self.ops.journal(self.op())?.steps;
        if let Some(step) = steps.iter().find(|step| {
            step.outcome == StepOutcome::Uncertain {} && step.action.operation != ELIGIBLE
        }) {
            return Ok(ours(&step.action).then(|| step.action.clone()));
        }
        Ok(Some(
            steps
                .into_iter()
                .rev()
                .map(|step| step.action)
                .find(|action| {
                    action.operation == UPDATE_APP && action.resource.eq_ignore_ascii_case(app)
                })
                .filter(ours)
                .unwrap_or_else(|| keyed(app)),
        ))
    }

    /// The observed fleet may serve the published route: the writer
    /// authority serves a head (no base transition), at the route's lineage
    /// and epoch; the tenant's reader app is ours and runs `desired` in a
    /// single active revision; every replica is unique, runs in that app and
    /// revision, and serves exactly that head at the route's lineage,
    /// binding and epoch within its staleness bound; and their number is
    /// within the desired bounds (a scale-in is verified only once the fleet
    /// is reduced). Proven afresh on every call, even after a retry's
    /// earlier proof was journaled: an endpoint is published only on a
    /// current observation.
    ///
    /// The journal is resolved only after that fresh proof. An uncertain
    /// proof of this fleet keyed by another ASCII casing of the app (no cloud
    /// effect) is the step this proof reconciles and settles; a settled proof
    /// skips journaling only while no step is uncertain, so the journal's
    /// guard refuses any other uncertain step before publication.
    fn eligible(
        &self,
        objects: &Objects,
        desired: &Desired,
        target: &str,
        (min, max): (u32, u32),
        (observed, at): (Option<&FleetObservation>, Option<Duration>),
    ) -> Result<(), ApiError> {
        let fleet = format!("fleet/{}", desired.resource);
        let observed = observed.ok_or_else(|| {
            conflict(
                "fleet_observation_unavailable",
                "no observation of the reader fleet and writer authority is available",
            )
        })?;
        let revision = match self.read(&desired.resource)? {
            Some(found)
                if found.owner.as_deref() == Some(self.owner().as_str())
                    && exact(desired, &found) =>
            {
                storage_free(&found)?;
                match found.revisions {
                    Revisions::Complete(revisions) => revisions
                        .into_iter()
                        .find(|r| r.active)
                        .map(|r| r.name)
                        .ok_or_else(unknown)?,
                    _ => return Err(unknown()),
                }
            }
            _ => {
                return Err(conflict(
                    "reader_revision_unproven",
                    "the tenant's reader app does not run its desired configuration in one active revision",
                ));
            }
        };
        let (snapshot, _) = objects.read()?;
        let route = snapshot
            .record_for(&self.intent.tenant_id)
            .ok_or_else(state_invalid)?;
        observed.check_route(route)?;
        let authority = &observed.authority;
        let head = match (authority.validate(), &authority.head) {
            (Ok(()), Some(head)) if authority.phase == authority::Phase::Serving => head,
            _ => {
                return Err(conflict(
                    "reader_base_transition",
                    "the writer authority is not serving a verified head",
                ));
            }
        };
        let ineligible = replica_ineligible;
        if authority.lineage != format!("{:016x}", route.lineage)
            || Some(authority.epoch) != route.epoch
        {
            return Err(ineligible());
        }
        let replicas = &observed.replicas;
        let mut names = std::collections::BTreeSet::new();
        if !replicas.iter().all(|r| names.insert(r.replica.as_str())) {
            return Err(conflict(
                "replica_identity_conflict",
                "two observed replicas share an identity",
            ));
        }
        if replicas.len() > max as usize {
            return Err(conflict(
                "reader_fleet_not_reduced",
                "more replicas run than the desired maximum; the scale-in is not verified",
            ));
        }
        if replicas.len() < min as usize {
            return Err(conflict(
                "reader_fleet_below_min",
                "fewer eligible replicas run than the desired minimum",
            ));
        }
        if replicas.iter().any(|r| {
            // The same app (ARM IDs compare ASCII case-insensitively).
            !r.app.eq_ignore_ascii_case(&desired.resource)
                || r.revision != revision
                || r.set_id != head.set_id
                || r.applied_sequence != head.sequence
                || r.lineage != route.lineage
                || r.binding_generation != route.binding_generation
                || Some(r.epoch) != route.epoch
                || r.failed
                || r.bound_ms == 0
        }) {
            return Err(ineligible());
        }
        // Each age as of now, after this proof's ARM and control reads.
        within_bounds(replicas, at)?;
        let keyed = |resource: &str| self.action(resource, ELIGIBLE, target, false);
        let steps = self.ops.journal(self.op())?.steps;
        let action = match steps
            .iter()
            .find(|step| step.outcome == StepOutcome::Uncertain {})
        {
            Some(step)
                if step.action.resource.eq_ignore_ascii_case(&fleet)
                    && step.action == keyed(&step.action.resource) =>
            {
                step.action.clone()
            }
            Some(_) => keyed(&fleet),
            None => {
                let action = keyed(&fleet);
                if steps.iter().any(|step| {
                    step.action == action && matches!(step.outcome, StepOutcome::Settled { .. })
                }) {
                    return Ok(());
                }
                action
            }
        };
        match self.ops.record_fenced(self.op(), &self.fence, &action)? {
            Decision::Dispatch(n) | Decision::Reconcile(n) => self.settle(n, "eligible"),
            Decision::Settled(_) => Ok(()),
        }
    }

    /// ITEM-013: control-owned recovery of the reader-apply pins of one
    /// replica proven stopped: only its own operation pins created no later
    /// than the stop, never an operator pin or another replica's. Each
    /// release is journaled before it is made and is idempotent. Needs the
    /// held reader reservation and the pin-scope proof (ITEM-008).
    pub(super) fn recover_pins(
        &self,
        objects: &Objects,
        sets: &Sets,
        scope: Option<&PinScope>,
        stopped: Option<&ReplicaStopped>,
        now: u64,
    ) -> Result<usize, ApiError> {
        let (snapshot, _) = objects.read()?;
        if self.intent.kind() != Kind::SetReaders
            || !matches!(
                holds(&snapshot, self.intent),
                Some(Slot::Reserved { receipt: None, .. })
            )
        {
            return Err(conflict(
                "operation_not_reserved",
                "pin recovery runs only within a held reader reservation",
            ));
        }
        let scope = scope.ok_or_else(pin_scope_unproven)?;
        scope.check(self.intent, &self.fence)?;
        scope.check_route(
            snapshot
                .record_for(&self.intent.tenant_id)
                .ok_or_else(state_invalid)?,
        )?;
        let stopped = stopped.ok_or_else(|| {
            conflict(
                "replica_stop_unproven",
                "no platform proof that the replica stopped",
            )
        })?;
        scope.check_pin_recovery()?;
        // The proof must name this tenant and one of the reader apps it
        // owned when the change was planned. Pins themselves carry only the
        // replica name (ITEM-008), so this binds the proof, not the pins.
        let journal = self.ops.journal(self.op())?;
        let owned = plan(&journal)
            .and_then(ReaderPlan::parse)
            .is_some_and(|plan| plan.readers().any(|app| app == stopped.app));
        if stopped.tenant != self.intent.tenant_id || !owned {
            return Err(conflict(
                "replica_stop_unproven",
                "the stop proof is not for one of this tenant's reader apps",
            ));
        }
        let release = |resource: &str, sequence: u64| {
            let mut parts = resource.splitn(3, '/');
            let (Some(kind), Some(set_id), Some(pin_id)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(state_invalid());
            };
            match kind {
                "pin" => sets.release(set_id, pin_id, now)?,
                "reader-pin" => sets.release_reader(set_id, pin_id)?,
                _ => return Err(state_invalid()),
            }
            self.settle(sequence, "released")
        };
        for step in journal.steps {
            if step.action.operation == RELEASE_PIN && step.outcome == (StepOutcome::Uncertain {}) {
                release(&step.action.resource, step.sequence)?;
            }
        }
        let reason = crate::server::reader_apply::pin_reason(&stopped.replica);
        let abandoned = |pin: &Pin| {
            pin.reason == reason
                && pin.kind == PinKind::Operation
                && pin.created_unix_ms <= stopped.stopped_unix_ms
        };
        // Record pins, then isolated reader pin objects (ITEM-008).
        let mut candidates = Vec::new();
        for record in sets.list()?.sets.into_iter().filter_map(|s| s.record) {
            for pin in record.pins.iter().filter(|pin| abandoned(pin)) {
                candidates.push(format!("pin/{}/{}", record.set_id, pin.id));
            }
        }
        for (set_id, pin) in sets.reader_pins()? {
            if abandoned(&pin) {
                candidates.push(format!("reader-pin/{set_id}/{}", pin.id));
            }
        }
        let mut released = 0;
        for resource in candidates {
            let action = self.action(&resource, RELEASE_PIN, &stopped.replica, true);
            match self.ops.record_fenced(self.op(), &self.fence, &action)? {
                Decision::Dispatch(n) | Decision::Reconcile(n) => {
                    release(&resource, n)?;
                    released += 1;
                }
                Decision::Settled(_) => {}
            }
        }
        Ok(released)
    }
}

fn routing_unqualified() -> ApiError {
    conflict(
        "reader_routing_unqualified",
        "routing reads to readers is not qualified; the route stays writer-only",
    )
}

fn readers_not_held() -> ApiError {
    conflict(
        "operation_not_provisionable",
        "the operation does not hold its uncancelled reader reservation",
    )
}

fn operation_cancelled() -> ApiError {
    conflict(
        "operation_cancelled",
        "a cancellation was requested; the retirement did not remove the route",
    )
}

enum Dispatched {
    /// Already settled earlier.
    Settled,
    /// Step `n` was refused by the port with no effect.
    Refused(u64, String),
    /// Step `n` awaits its readback, with its cloud operation's outcome.
    Pending(u64, Outcome),
}

/// A cloud operation's polled state.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Succeeded,
    Failed(String),
    /// Not known to be terminal: it may still act.
    Open,
}

/// A settled hold step: held, or released after a cancellation.
fn held(observed: &str) -> Result<(), ApiError> {
    if observed == "held" {
        Ok(())
    } else {
        Err(operation_cancelled())
    }
}

fn created(observed: &str) -> Result<(), ApiError> {
    match observed {
        "created" => Ok(()),
        "conflict" => Err(ownership_conflict()),
        _ => Err(failed()),
    }
}

/// Ours, as configured, provisioned and, for an app, with a complete
/// inventory whose single active revision runs the configuration.
pub(super) fn exact(desired: &Desired, found: &Observed) -> bool {
    let revision = match &found.revisions {
        Revisions::NotApplicable => !desired.app,
        Revisions::Complete(revisions) => {
            let active: Vec<_> = revisions.iter().filter(|r| r.active).collect();
            desired.app && active.len() == 1 && active[0].config_digest == desired.config_digest
        }
        Revisions::Incomplete => false,
    };
    found.config_digest == desired.config_digest && found.succeeded && revision
}

/// Resources of `operation` steps settled as one of `observed`, in order.
fn apps(journal: &Journal, operation: &str, observed: &[&str]) -> Vec<String> {
    journal
        .steps
        .iter()
        .filter(|step| {
            step.action.operation == operation
                && matches!(&step.outcome, StepOutcome::Settled { observed: o } if observed.contains(&o.as_str()))
        })
        .map(|step| step.action.resource.clone())
        .collect()
}

fn readers_unanchored() -> ApiError {
    conflict(
        "readers_unanchored",
        "the tenant's route was not published by a sealed lifecycle operation",
    )
}

fn readers_unverified() -> ApiError {
    conflict(
        "readers_unverified",
        "the reader change was not verified and reserved; reserve it first",
    )
}

fn retirement_mismatch() -> ApiError {
    conflict(
        "retirement_receipt_mismatch",
        "the tenant's sealed activation, receipt or route does not match the retirement",
    )
}

/// The tenant's latest sealed receipt and the apps it owns; see
/// `Driver::anchor`. Read-only: it needs no actuator claim. ITEM-013: an
/// anchor whose reader app names one of its writer apps (ASCII
/// case-insensitively) is refused (`reader_app_mismatch`) for every caller,
/// retirement included; apps are deduplicated by the same identity.
fn anchor_of(
    ops: &Operations,
    intent: &Intent,
    objects: &Objects,
    mismatch: fn() -> ApiError,
) -> Result<Anchor, ApiError> {
    let (snapshot, _) = objects.read()?;
    anchor_in(ops, intent, &snapshot, mismatch)
}

fn anchor_in(
    ops: &Operations,
    intent: &Intent,
    snapshot: &Snapshot,
    mismatch: fn() -> ApiError,
) -> Result<Anchor, ApiError> {
    let Some(Slot::Released {
        operation_id,
        terminal_digest,
    }) = snapshot.lifecycle(&intent.tenant_id).map(|e| &e.slot)
    else {
        return Err(mismatch());
    };
    let Some((terminal, digest)) = ops.read_terminal(operation_id)? else {
        return Err(mismatch());
    };
    if digest != *terminal_digest || terminal.tenant_id != intent.tenant_id {
        return Err(mismatch());
    }
    let (anchor, terminal, hop) = match &terminal.outcome {
        TerminalOutcome::Succeeded { .. } => (operation_id.clone(), terminal, None),
        TerminalOutcome::Cancelled => {
            let journal = ops.journal(operation_id)?;
            let mut words = plan(&journal).ok_or_else(mismatch)?.split(' ');
            let anchor = words.next().ok_or_else(mismatch)?.to_owned();
            let planned_route = words.next().ok_or_else(mismatch)?.to_owned();
            let Some((terminal, _)) = ops.read_terminal(&anchor)? else {
                return Err(mismatch());
            };
            match &terminal.outcome {
                TerminalOutcome::Succeeded { receipt } if receipt.operation_id == anchor => {}
                _ => return Err(mismatch()),
            }
            (anchor, terminal, Some(planned_route))
        }
        TerminalOutcome::Retired => return Err(mismatch()),
        TerminalOutcome::Transferred { .. } => return Err(mismatch()),
    };
    let TerminalOutcome::Succeeded { receipt } = terminal.outcome else {
        return Err(mismatch());
    };
    if terminal.tenant_id != intent.tenant_id {
        return Err(mismatch());
    }
    let route = snapshot
        .record_for(&intent.tenant_id)
        .cloned()
        .ok_or_else(mismatch)?;
    let current = control_state::route_digest(&route);
    let journal = ops.journal(&anchor)?;
    let reader_plan = plan(&journal).and_then(ReaderPlan::parse);
    // ITEM-013: after a cancelled change (only a cancel can leave it
    // so), the route may be the receipt's with the endpoint the anchor
    // published withdrawn: it stays withdrawn, and the next change
    // plans from it (its fleet is unverified until then).
    let withdrawn = match (&hop, &reader_plan) {
        (Some(_), Some(plan)) if current != receipt.route_digest => {
            plan.endpoint.clone().filter(|endpoint| {
                plan.target == receipt.route_digest
                    && control_state::reader_withdrawn(&route, &receipt.route_digest, endpoint)
            })
        }
        _ => None,
    };
    if current != receipt.route_digest && withdrawn.is_none() {
        return Err(mismatch());
    }
    // The cancelled change was planned on the receipt's route, or on
    // that route withdrawn (a change after an earlier cancel).
    if let Some(planned) = &hop
        && *planned != receipt.route_digest
        && !(withdrawn.is_some() && *planned == current)
    {
        return Err(mismatch());
    }
    let created = apps(&journal, CREATE_APP, &["created"]);
    let mut owned: Vec<App> = match reader_plan {
        Some(plan) => plan
            .apps
            .into_iter()
            .chain(created.into_iter().map(|name| App { name, reader: true }))
            .collect(),
        None => created
            .into_iter()
            .map(|name| App {
                name,
                reader: false,
            })
            .collect(),
    };
    readers_disjoint(&owned)?;
    let mut seen = std::collections::BTreeSet::new();
    owned.retain(|app| seen.insert(app.name.to_ascii_lowercase()));
    Ok(Anchor {
        operation_id: anchor,
        receipt,
        route,
        withdrawn,
        apps: owned,
        released: (operation_id.clone(), terminal_digest.clone()),
    })
}

/// The read-only checks of `Driver::reserve_planned`: the operation is not
/// sealed and has a settled plan; `None` when it already holds the slot
/// reserved against that plan's route, else the current anchor (which must
/// be the plan's anchor operation and route) and the route to reserve.
/// Anything else refuses (`mismatch` for a missing, stale or differently
/// bound plan). It needs no actuator claim and writes nothing; the
/// reservation CAS still decides a race.
fn planned_anchor(
    ops: &Operations,
    intent: &Intent,
    objects: &Objects,
    mismatch: fn() -> ApiError,
) -> Result<Option<(Anchor, String)>, ApiError> {
    if ops.read_terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let journal = ops.journal(&intent.operation_id)?;
    let mut words = plan(&journal).ok_or_else(mismatch)?.split(' ');
    let (Some(planned), Some(route)) = (words.next(), words.next()) else {
        return Err(mismatch());
    };
    let (snapshot, _) = objects.read()?;
    if let Some(slot) = holds(&snapshot, intent) {
        return match slot {
            Slot::Reserved {
                expected_route: Some(held),
                ..
            } if held == route => Ok(None),
            _ => Err(mismatch()),
        };
    }
    let anchor = anchor_of(ops, intent, objects, mismatch)?;
    if anchor.operation_id != planned || anchor.planned() != route {
        return Err(mismatch());
    }
    Ok(Some((anchor, route.to_owned())))
}

/// The owner tag the operation's resources carry.
fn owner_of(intent: &Intent) -> String {
    format!("{OWNER_TAG}:{}", intent.tenant_id)
}

/// The journal action `intent`'s driver keys for `operation` on `resource`
/// at `detail` ([`Driver`]'s `action`).
fn keyed(
    intent: &Intent,
    resource: &str,
    operation: &str,
    detail: &str,
    destructive: bool,
) -> Action {
    Action {
        resource: resource.to_owned(),
        operation: operation.to_owned(),
        request_digest: sha256_hex(
            format!("{}\0{resource}\0{operation}\0{detail}", owner_of(intent)).as_bytes(),
        ),
        destructive,
    }
}

/// Staging and dispatch must agree on whether this exact create has a step.
pub(super) fn create_action(intent: &Intent, desired: &Desired) -> Action {
    let operation = if desired.app { CREATE_APP } else { CREATE };
    keyed(
        intent,
        &desired.resource,
        operation,
        &desired.config_digest,
        false,
    )
}

/// EPIC-008 ITEM-020: whether every step `journal` holds is one of the
/// settled, read-only verifies a present reader change records before its
/// reader app's create or in-place update: its plan ([`reader_plan`]'s
/// `control/receipt` verify keyed by the intent's request digest) or
/// [`Driver`]'s verify of one of `profile`'s pre-existing resources at its
/// configuration. None may be uncertain, carry a cloud operation handle or
/// be destructive; any other step (a create, update, eligibility proof,
/// stop, pin release, guard or a verify keyed otherwise) is not one. True
/// for an empty journal. Such a history recorded no cloud effect to
/// recover: the reader action its plan takes is still new.
pub(super) fn reader_steps_read_only(
    journal: &Journal,
    intent: &Intent,
    profile: &Preflighted,
) -> bool {
    let plan = Action {
        resource: PLAN.to_owned(),
        operation: VERIFY.to_owned(),
        request_digest: intent.request_digest.clone(),
        destructive: false,
    };
    journal.steps.iter().all(|step| {
        matches!(step.outcome, StepOutcome::Settled { .. })
            && step.arm_operation.is_none()
            && (step.action == plan
                || profile.profile.resources.iter().any(|desired| {
                    desired.ownership == Ownership::Verified
                        && step.action
                            == keyed(
                                intent,
                                &desired.resource,
                                VERIFY,
                                &desired.config_digest,
                                false,
                            )
                }))
    })
}

fn plan(journal: &Journal) -> Option<&str> {
    journal.steps.iter().find_map(|step| match &step.outcome {
        StepOutcome::Settled { observed }
            if step.action.resource == PLAN && step.action.operation == VERIFY =>
        {
            Some(observed.as_str())
        }
        _ => None,
    })
}

/// ITEM-013: the facts a `set_readers` cancel is judged on
/// ([`control_state::Snapshot::request_cancel_readers`]): the endpoint an
/// in-place (present) change plans (None for a removal or an unplanned
/// change) and whether it journaled an in-place update.
pub(super) fn reader_cancel_facts(journal: &Journal, payload: &Payload) -> (Option<String>, bool) {
    let endpoint = match payload {
        Payload::SetReaders {
            fleet: Fleet::Present { .. },
            ..
        } => plan(journal)
            .and_then(ReaderPlan::parse)
            .and_then(|plan| plan.endpoint),
        _ => None,
    };
    (endpoint, reader_update_dispatched(journal))
}

pub(super) fn reader_update_dispatched(journal: &Journal) -> bool {
    journal
        .steps
        .iter()
        .any(|step| step.action.operation == UPDATE_APP)
}

/// Called by the sealing journal CAS: a cancelled operation ends only once
/// every app it created is deleted, a retirement only once every planned
/// app is proven stopped (or absent), and a reader change (EPIC-005) only
/// once its reader app is created or updated and its fleet proven eligible,
/// or, for a removal, every reader app is proven stopped (or absent).
pub(super) fn terminal_ready(
    journal: &Journal,
    payload: &Payload,
    outcome: &TerminalOutcome,
) -> Result<(), ApiError> {
    match outcome {
        TerminalOutcome::Succeeded { .. } => {
            let Payload::SetReaders { fleet, .. } = payload else {
                return Ok(());
            };
            let ready = match fleet {
                Fleet::Present { .. } => {
                    (!apps(journal, CREATE_APP, &["created"]).is_empty()
                        || !apps(journal, UPDATE_APP, &["updated"]).is_empty())
                        && !apps(journal, ELIGIBLE, &["eligible"]).is_empty()
                }
                Fleet::Absent {} => {
                    let stopped = apps(journal, STOP_APP, &["stopped", "absent"]);
                    plan(journal)
                        .and_then(ReaderPlan::parse)
                        .is_some_and(|plan| {
                            plan.readers().all(|app| stopped.iter().any(|s| s == app))
                        })
                }
            };
            if ready {
                Ok(())
            } else {
                Err(conflict(
                    "readers_incomplete",
                    "the reader app is not proven updated and eligible, or a removed reader app is not proven stopped",
                ))
            }
        }
        TerminalOutcome::Cancelled => {
            let deleted = apps(journal, DELETE_APP, &["deleted", "absent"]);
            let held = journal
                .steps
                .iter()
                .any(|step| step.action.resource == GUARD);
            let released = journal.steps.iter().any(|step| {
                step.action.resource == GUARD
                    && step.action.operation == RELEASE
                    && matches!(&step.outcome, StepOutcome::Settled { .. })
            });
            // ITEM-013: an update or stop that may still act (its cloud
            // operation never proven terminal) holds the seal: a cancelled
            // change must not anchor the next one while it can still act.
            let acting = journal.steps.iter().any(|step| {
                matches!(step.action.operation.as_str(), UPDATE_APP | STOP_APP)
                    && step.outcome == (StepOutcome::Uncertain {})
            });
            if apps(journal, CREATE_APP, &["created"])
                .iter()
                .all(|app| deleted.contains(app))
                && (!held || released)
                && !acting
            {
                Ok(())
            } else {
                Err(conflict(
                    "cleanup_pending",
                    "an app this operation created is not deleted yet, an update or stop it sent is not proven terminal, or its lifecycle guard is not released; run the cleanup",
                ))
            }
        }
        TerminalOutcome::Retired => {
            let stopped = apps(journal, STOP_APP, &["stopped", "absent"]);
            match plan(journal) {
                Some(plan)
                    if plan
                        .split(' ')
                        .skip(2)
                        .all(|app| stopped.iter().any(|s| s == app)) =>
                {
                    Ok(())
                }
                _ => Err(conflict(
                    "retirement_incomplete",
                    "a planned app is not proven stopped",
                )),
            }
        }
        // DD-009 decision 28: a transfer takes no cloud step. Its evidence
        // is its sealed phase two, which the seal reads before this and the
        // release reads again.
        TerminalOutcome::Transferred { .. } => Ok(()),
    }
}
