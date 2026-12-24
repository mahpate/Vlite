//! DD-006 writer key delivery. The locked admin rereads the
//! linked accepted create, the private original and the retained launch,
//! then creates the target writer app once: its exact retained body
//! (digest-pinned image, explicit command and args, sole key input) plus
//! exactly one ACA app secret `{name, value}`, the shape of the existing
//! app-secret contract (`secret-application.ps1`), sent only after the app
//! reads absent. A body carrying the generated seed installer
//! ([`aca::seed_install_operation`]) also receives the
//! operation-bound install bundle ([`seed::install::bundle`]) its init
//! container verifies and places before the writer starts, and its
//! writer's inert startup token (W-AUTH), freshly minted here for the one
//! create and projected only to the writer as `--token-file`, and five
//! generated public configuration files mounted only by the writer. A value-free
//! intent (binding the bundle's digest, never the token) is created before
//! the body exists; once it exists no value is sent again, only the app is
//! read back.
//! A disposable successor uses a separate reviewed intent and admission,
//! a fresh token and six projected files instead of an installer bundle.
//!
//! Delivery follows `seed-writer`: nothing is read or sent until the exact
//! seed for this writer is published to its configured storage and still
//! verifies, and the intent records that seed's lineage and digest so the
//! key a writer receives is bound to the database it was seeded with.
//!
//! ACA ignores `If-None-Match: *`, so a pre-read 404 alone does not make the
//! PUT create-only. The one production transport
//! ([`crate::server::tenant_provisioning::arm::KeyDelivery`]) therefore holds
//! the PUT to the operation-bound create contract: the writer must sit at the
//! operation's bound name inside a live-proven RBAC isolation boundary, the
//! token must carry the proven actuator, and a found app reads as present
//! only when ARM records our identity as its creator. Neither a 2xx nor a
//! listed secret name proves the bytes a writer received or what it runs:
//! writer activation stays refused until that provenance evidence exists.
use super::*;
use crate::server::tenant_provisioning::{archive_target, digest, resource_id};
use crate::server::unique_json::UniqueJson;
use reqwest::blocking::Request;
use reqwest::{Method, Url};

pub(in crate::server::tenant_provisioning) const BASE: &str = "https://management.azure.com";
pub(in crate::server::tenant_provisioning) const API_VERSION: &str = "2026-07-01";
const INTENT: &str = "writer-key-delivery.json";
const SCHEMA: &str = "vlite.writer-key-delivery/3";
/// The journal action of a key-only writer create (one per operation).
const CREATE_WRITER: &str = "writer-key-delivery";
/// The observation a settled key-only create step records.
const NAMES_PRESENT: &str = "writer key names present";

/// The fenced journal step a key-only create is recorded as before its
/// intent exists, binding the exact value-free intent `record`. A
/// generated installer's create is recorded as its install instead
/// ([`seed::install::authorize`]).
fn create_action(operation_id: &str, record: &[u8]) -> Action {
    Action {
        resource: CREATE_WRITER.to_owned(),
        operation: CREATE_WRITER.to_owned(),
        request_digest: sha256_hex(
            format!(
                "vlite.writer-key-delivery/1\0{operation_id}\0{}",
                sha256_hex(record)
            )
            .as_bytes(),
        ),
        destructive: false,
    }
}

/// Whether a writer key delivery intent of `operation_id` exists: once it
/// may, the writer may have been created, and no action of the operation
/// can delete it (EPIC-004 ITEM-011), so the operation never seals
/// `Cancelled`. Read by the sealing journal CAS.
pub(in crate::server::tenant_provisioning) fn recorded(
    ops: &Operations,
    operation_id: &str,
) -> Result<bool, ApiError> {
    Ok(ops.get(&ops.name(operation_id, INTENT))?.is_some())
}

/// Seals [`Transport`]: only the bound production adapter and test
/// recordings implement it.
pub(in crate::server::tenant_provisioning) mod sealed {
    pub trait Sealed {}
}
#[cfg(all(test, target_os = "linux"))]
pub(in crate::server::tenant_provisioning) use sealed::Sealed as Recording;

/// Read the declared storage child and send requests only to the bound writer.
/// Bound the replies and never redirect, retry or list secret values.
pub(in crate::server::tenant_provisioning) trait Transport:
    sealed::Sealed
{
    fn storage(&self, id: &str) -> Result<Option<Value>, String>;
    /// A successor PUT must revalidate its consumed intent and Pending
    /// witness after management-token acquisition, immediately before send.
    fn send(
        &self,
        request: Request,
        confirm: Option<&dyn Fn() -> Result<(), ApiError>>,
    ) -> Result<Reply, ApiError>;

    /// ITEM-010: proves, by one authenticated GET-only read, that the
    /// writer app `url` addresses declares `identity`, mapped on Azure to
    /// its client ID and a distinct principal in the management tenant;
    /// the adapter refuses its secret-bearing installer create otherwise.
    /// Sends nothing else.
    fn associate(
        &self,
        url: &Url,
        identity: &crate::server::tenant_provisioning::reader_inputs::Identity,
    ) -> Result<(), ApiError>;
}

pub(in crate::server::tenant_provisioning) struct Reply {
    pub(in crate::server::tenant_provisioning) status: u16,
    pub(in crate::server::tenant_provisioning) bytes: Vec<u8>,
}

/// Neither outcome is runtime proof.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) enum Delivery {
    /// This call sent the one create and ARM answered 2xx.
    Dispatched,
    /// A later read found the app on the retained launch and naming the key
    /// secret; the value it holds is not observed.
    NamesPresent,
}

fn unconfirmed() -> ApiError {
    conflict(
        "writer_key_delivery_unconfirmed",
        "writer key delivery may have been applied; reconcile the exact writer app read-only, never resend or rotate the key",
    )
}

fn target() -> ApiError {
    conflict(
        "writer_key_delivery_target_unproven",
        "the target writer app is not proven absent or bound to the retained launch; no key is sent",
    )
}

fn launch() -> ApiError {
    conflict(
        "writer_key_delivery_launch_unbound",
        "the retained writer launch is not a key-only create this path can deliver",
    )
}

fn unstaged() -> ApiError {
    conflict(
        "writer_key_delivery_seed_unstaged",
        "the writer's seed is not yet created and published with this original (run seed-writer); no key is sent",
    )
}

fn mismatch() -> ApiError {
    conflict(
        "writer_key_delivery_intent_mismatch",
        "the recorded writer key delivery intent does not match the retained create, launch or original",
    )
}

/// The `environmentId`/`managedEnvironmentId` values `app` declares.
pub(super) fn environments(app: &Value) -> Vec<&str> {
    ["environmentId", "managedEnvironmentId"]
        .iter()
        .filter_map(|k| app.get("properties")?.get(*k))
        .map(|v| v.as_str().unwrap_or_default())
        .collect()
}

/// Every `secretRef` anywhere in `value` (`None` if one is not a string).
pub(in crate::server::tenant_provisioning) fn refs<'a>(
    value: &'a Value,
    found: &mut Vec<&'a str>,
) -> Option<()> {
    match value {
        Value::Array(items) => items.iter().try_for_each(|v| refs(v, found)),
        Value::Object(map) => map.iter().try_for_each(|(k, v)| {
            if k.eq_ignore_ascii_case("secretRef") {
                found.push(v.as_str()?);
                Some(())
            } else {
                refs(v, found)
            }
        }),
        _ => Some(()),
    }
}

fn container(app: &Value) -> Option<&Value> {
    let containers = app.pointer("/properties/template/containers")?.as_array()?;
    (containers.len() == 1).then(|| &containers[0])
}

fn writer_url(writer: &str) -> Result<Url, ApiError> {
    let mut url = Url::parse(&format!("{BASE}{writer}")).map_err(|_| launch())?;
    url.query_pairs_mut()
        .append_pair("api-version", API_VERSION);
    Ok(url)
}

/// A read-only GET: `Some(None)` absent, `Some(Some(app))` present, `None`
/// unknown.
fn observe(arm: &dyn Transport, url: &Url) -> Option<Option<Value>> {
    let reply = arm
        .send(Request::new(Method::GET, url.clone()), None)
        .ok()?;
    match reply.status {
        404 => Some(None),
        200 if reply.bytes.len() <= 4 * 1024 * 1024 => {
            serde_json::from_slice::<UniqueJson>(&reply.bytes)
                .ok()
                .map(|v| v.0)
                .filter(Value::is_object)
                .map(Some)
        }
        _ => None,
    }
}

fn secret_names(name: &str, body: &Value) -> Value {
    let mut names = vec![json!({"name":name})];
    if let Some(op) = aca::seed_install_operation(body) {
        names.push(json!({"name":aca::seed_bundle_name(&op)}));
        names.push(json!({"name":aca::seed_token_name(&op)}));
        names.extend(runtime::layout(&op).map(|(_, name)| json!({"name":name})));
    }
    Value::Array(names)
}

const INIT_CONTAINERS: &str = "/properties/template/initContainers";
const EPHEMERAL_STORAGE: &str = "ephemeralStorage";

/// The ephemeral storage ACA documents for a container's vCPUs (0.25:
/// 1 GiB; 0.5: 2 GiB; 1: 4 GiB; more: 8 GiB), which its readback reports
/// as `resources.ephemeralStorage` for a container stated without one.
/// `None` for stated `resources` that name one, or any other cpu.
pub(in crate::server::tenant_provisioning) fn ephemeral_default(
    resources: Option<&Value>,
) -> Option<&'static str> {
    let resources = resources?.as_object()?;
    if resources.contains_key(EPHEMERAL_STORAGE) {
        return None;
    }
    let cpu = resources.get("cpu")?.as_f64()?;
    [(0.25, "1Gi"), (0.5, "2Gi"), (1.0, "4Gi")]
        .into_iter()
        .find_map(|(vcpu, size)| (cpu == vcpu).then_some(size))
        .or((cpu > 1.0).then_some("8Gi"))
}

/// Live container `found` reports exactly the ephemeral storage ACA adds
/// to `want`, which states none.
fn defaulted(found: &Value, want: &Value) -> bool {
    ephemeral_default(want.get("resources")).is_some_and(|size| {
        found
            .pointer("/resources/ephemeralStorage")
            .and_then(Value::as_str)
            == Some(size)
    })
}

/// `container`'s `resources` name an ephemeral storage, in any form.
fn names_storage(container: &Value) -> bool {
    container
        .get("resources")
        .and_then(Value::as_object)
        .is_some_and(|r| r.contains_key(EPHEMERAL_STORAGE))
}

/// `found`'s init containers are `body`'s (ITEM-010). ACA adds its default
/// `resources.ephemeralStorage` to a container stated without one, so for
/// a generated installer whose body's main and every init container omit
/// it, a live main reporting that key binds only when it and every live
/// init report exactly the documented default for their stated cpu, each
/// init then compared without it; a live main reporting it otherwise
/// (alone, another size or type, null) never binds. Every other case,
/// field and value compares exactly.
fn init_bound(found: &Value, body: &Value) -> bool {
    let (found_init, body_init) = (
        found.pointer(INIT_CONTAINERS),
        body.pointer(INIT_CONTAINERS),
    );
    let (Some(Value::Array(live)), Some(Value::Array(want)), Some(main), Some(stated)) =
        (found_init, body_init, container(found), container(body))
    else {
        return found_init == body_init;
    };
    if !names_storage(main) || names_storage(stated) || want.iter().any(names_storage) {
        return live == want;
    }
    defaulted(main, stated)
        && live.len() == want.len()
        && live.iter().zip(want).all(|(live, want)| {
            let mut live = live.clone();
            defaulted(&live, want)
                && live
                    .get_mut("resources")
                    .and_then(Value::as_object_mut)
                    .and_then(|r| r.remove(EPHEMERAL_STORAGE))
                    .is_some()
                && live == *want
        })
}

/// The approved successor has no installer. ARM's desired-subset digest
/// alone would allow additional init containers and literal env overrides.
pub(in crate::server::tenant_provisioning) fn successor_bound(
    operation: &str,
    id: &str,
    body: &Value,
    found: &Value,
) -> Option<()> {
    let (_, name) = id.rsplit_once('/')?;
    let key = aca::seed_key_reference(operation).ok()?;
    let mut names = Vec::new();
    refs(body, &mut names)?;
    let want: std::collections::BTreeSet<_> = names.iter().copied().map(str::to_owned).collect();
    let mut observed = Vec::new();
    refs(found, &mut observed)?;
    let main = container(found)?;
    let stated = container(body)?;
    first_writer::consumption_allowance(body).ok()?;
    if !aca::is_bound_app_name(operation, name)
        || !aca::at(found, &["type"]).ok()??.as_str()?.eq_ignore_ascii_case("Microsoft.App/containerApps")
        || !aca::replica_storage_matches(body, found)
        || ["name", "image", "command", "args", "env", "volumeMounts"].iter().any(|field| {
            !matches!(aca::at(main, &[field]), Ok(Some(value)) if value == &stated[field])
        })
        || names.len() != 8
        || want.len() != names.len()
        || !want.contains(key.split_once('@')?.0)
        || !want.contains(&aca::seed_token_name(operation)?)
        || observed != names
        || aca::secret_inventory_drift(want, found)
    {
        return None;
    }
    Some(())
}

/// The live app carries the operation's owner, the bound environment and
/// the retained launch (its generated installer, if any, included, as
/// [`init_bound`] reads it), and names exactly the delivered secrets.
fn bound(
    found: &Value,
    body: &Value,
    writer: &str,
    owner: &str,
    environment: &str,
    name: &str,
) -> bool {
    common_origin(found, body, writer, owner, environment)
        && found.pointer("/properties/configuration/secrets") == Some(&secret_names(name, body))
        && init_bound(found, body)
        && matches!((container(found), container(body)), (Some(live), Some(want))
            if ["name", "image", "command", "args", "env", "volumeMounts"].iter().all(|k| live.get(k) == want.get(k)))
}

fn common_origin(
    found: &Value,
    body: &Value,
    writer: &str,
    owner: &str,
    environment: &str,
) -> bool {
    let live = environments(found);
    found
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.eq_ignore_ascii_case(writer))
        && found
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.eq_ignore_ascii_case("Microsoft.App/containerApps"))
        && !aca::identity_drift(Some(body), found)
        && found.pointer("/properties/template/volumes")
            == body.pointer("/properties/template/volumes")
        && digest::observed_digest(body, found) == digest::config_digest(body)
        && !live.is_empty()
        && live.iter().all(|e| e.eq_ignore_ascii_case(environment))
        && found
            .get("tags")
            .and_then(|t| t.get(aca::OWNER_TAG))
            .and_then(Value::as_str)
            == Some(owner)
}

/// The same operation-bound launch can be checked before the capacity file
/// and Pending witness exist. It cannot carry or deliver credentials.
pub(in crate::server::tenant_provisioning) struct Compute<'a> {
    pub(super) operation: &'a str,
    pub(super) writer: &'a str,
    pub(super) body: &'a Value,
}

impl Compute<'_> {
    pub(in crate::server::tenant_provisioning) fn launch(&self) -> (&str, &str, &Value) {
        (self.operation, self.writer, self.body)
    }
}

/// Constructible only within custody, from the already-validated original
/// operation; outside it, a read-only view of the one reviewed successor
/// its writer key delivery binds to
/// ([`crate::server::tenant_provisioning::worker::successor_delivery`]).
pub(in crate::server::tenant_provisioning) struct Successor<'a> {
    pub(super) original: &'a Original,
    pub(super) loaded: &'a Loaded,
    pub(super) profile: &'a aca::Profile,
    pub(super) body: &'a Value,
    pub(super) files: &'a [runtime::FileProjection; 6],
    pub(super) pending: &'a projection::Pending,
}

impl<'a> Successor<'a> {
    pub(super) fn compute(&self) -> Compute<'_> {
        Compute {
            operation: self.operation_id(),
            writer: self.writer(),
            body: self.body(),
        }
    }

    pub(in crate::server::tenant_provisioning) fn operation_id(&self) -> &'a str {
        &self.loaded.intent.operation_id
    }

    /// The original operation's one writer resource ID.
    pub(in crate::server::tenant_provisioning) fn writer(&self) -> &'a str {
        &self.original.writer
    }

    pub(in crate::server::tenant_provisioning) fn body(&self) -> &'a Value {
        self.body
    }

    /// The six materialized runtime files.
    pub(in crate::server::tenant_provisioning) fn files(&self) -> &'a [runtime::FileProjection; 6] {
        self.files
    }

    pub(in crate::server::tenant_provisioning) fn owner(&self) -> String {
        format!("{}:{}", aca::OWNER_TAG, self.loaded.intent.tenant_id)
    }
}

impl Successor<'_> {
    /// The original bootstrap already excludes cancellation. Consume a
    /// separate create-only intent, never a second install or transfer.
    pub(super) fn deliver(
        &self,
        ops: &Operations,
        arm: &dyn Transport,
        record: &[u8],
        (evidence, usages): (
            &aca::preflight_evidence::SuccessorRecord<'_>,
            &dyn aca::preflight_evidence::Usages,
        ),
        before_create: impl FnOnce() -> Result<(), ApiError>,
        recheck: impl Fn() -> Result<projection::Projection, ApiError>,
    ) -> Result<Delivery, ApiError> {
        let intent = &self.loaded.intent;
        let op = &intent.operation_id;
        let writer = &self.original.writer;
        let owner = self.owner();
        let url = writer_url(writer)?;
        let environments = environments(self.body);
        let [environment] = environments.as_slice() else {
            return Err(launch());
        };
        let key = ops.name(op, SUCCESSOR_INTENT);
        let verify = || {
            let (saved, version) = ops.get(&key)?.ok_or_else(unconfirmed)?;
            if saved != record || version.trim().is_empty() {
                return Err(mismatch());
            }
            Ok(version)
        };
        let confirm = |version: &str| {
            let window = recheck()?;
            if verify()? != version {
                return Err(mismatch());
            }
            Ok(window)
        };
        let reconcile = || {
            let version = verify()?;
            let found = observe(arm, &url).flatten().ok_or_else(unconfirmed)?;
            if !common_origin(&found, self.body, writer, &owner, environment)
                || successor_bound(op, writer, self.body, &found).is_none()
                || found
                    .pointer("/properties/provisioningState")
                    .and_then(Value::as_str)
                    != Some("Succeeded")
            {
                return Err(target());
            }
            confirm(&version)?.check_window(crate::server::serve_mode::unix_ms())?;
            Ok(Delivery::NamesPresent)
        };
        if ops.get(&key)?.is_some() {
            return reconcile();
        }
        before_create()?;
        let reference = aca::seed_key_reference(op)?;
        let (name, _) = reference.split_once('@').ok_or_else(launch)?;
        let token = aca::seed_token_name(op).ok_or_else(launch)?;
        let identity = installer_identity(ops, self.loaded, self.profile, self.body)?;
        if self.original.reference != reference
            || identity.nil_client()
            || !runtime::matches_identity(self.body, &identity)
        {
            return Err(launch());
        }
        if observe(arm, &url).ok_or_else(target)?.is_some() {
            return Err(target());
        }
        arm.associate(&url, &identity)?;
        // Quota is not reserved. Check it before consuming the one-shot
        // intent and again after token acquisition, never on reconciliation.
        let compute = || evidence.check(&self.compute(), |env| usages.quota_usage(env));
        let current = |window: projection::Projection| {
            evidence.current()?;
            window.check_window(crate::server::serve_mode::unix_ms())
        };
        compute()?;
        current(recheck()?)?;
        // A lost Blob response that reads back as applied is not permission
        // to send. Only the caller with an unambiguous create may do so.
        let Some(version) = ops.create_version(&key, record)? else {
            return reconcile();
        };
        if verify()? != version {
            return Err(mismatch());
        }
        current(confirm(&version)?)?;
        let launch = Launch::Successor {
            token: &token,
            files: self.files,
            confirm: &|| {
                compute()?;
                current(confirm(&version)?)
            },
        };
        match self
            .original
            .create_writer(arm, url, self.body, name, launch, &owner)
        {
            Ok(reply) if (200..300).contains(&reply.status) => Ok(Delivery::Dispatched),
            _ => Err(unconfirmed()),
        }
    }
}

pub(super) const SUCCESSOR_INTENT: &str = "successor-delivery.json";

/// Delivers the retained original to the writer linked to `deployment`, at
/// most once. Only the locked admin's custody can supply the original;
/// the caller supplies no body, name or value. `fence` must still hold the
/// open operation (the claim that seeded it) before anything is recorded,
/// written or sent; a generated installer's install is first recorded
/// as a fenced journal step ([`seed::install::authorize`]) and settled to
/// the delivered bundle only on the writer's bound readback. This same
/// unresolved install covers authority bootstrap before the app PUT, so
/// cancellation cannot release the reservation between the two. A key-only
/// create is likewise a fenced step, recorded once the target reads absent
/// and before its intent exists, and settled only on that readback.
pub(in crate::server::tenant_provisioning) fn deliver(
    deployments: &Deployments,
    deployment: &str,
    fence: &Fence,
    arm: &dyn Transport,
    client_id: Option<String>,
    approved: Option<&admin::ApprovedInstaller>,
    connect: impl Fn(&cloud_backup::Target) -> Result<cloud_backup::Sets, ApiError>,
) -> Result<Delivery, ApiError> {
    let ops = deployments.ops();
    let handoff = deployments.handoff()?;
    let (loaded, profile, _) = archive_target::linked_writer(ops, deployment)?;
    if profile.seed_key_version().is_none() {
        return Err(launch());
    }
    let custody = deployments.custody()?;
    let original = custody.original(ops, &loaded, &profile, None)?;
    let intent = &loaded.intent;
    let writer = &original.writer;
    let body = profile.bodies().get(writer).ok_or_else(launch)?;
    let name = original.reference.split_once('@').ok_or_else(launch)?.0;
    let environment = match environments(body)[..] {
        [one] => one,
        _ => return Err(launch()),
    };
    // A generated installer must be this create's own; its bundle and
    // startup token and generated runtime are the only additions admitted.
    let install_names = match aca::seed_install_operation(body) {
        None => None,
        Some(op) if op == intent.operation_id => Some((
            aca::seed_bundle_name(&op).ok_or_else(launch)?,
            aca::seed_token_name(&op).ok_or_else(launch)?,
        )),
        Some(_) => return Err(launch()),
    };
    let bundle_name = install_names.as_ref().map(|(bundle, _)| bundle.clone());
    let install = install_names
        .as_ref()
        .map(|(bundle, token)| (bundle.as_str(), token.as_str()));
    let screened = aca::without_seed_install_volume(body);
    let mut secrets = Vec::new();
    // The key is referenced once by the writer (and once more by a
    // generated installer); the bundle only by the installer's volume, the
    // token only by the writer's token volume.
    let layout = runtime::layout(&intent.operation_id);
    let mut wanted = vec![name];
    if let Some((bundle, token)) = install {
        wanted.extend([name, bundle, token]);
        wanted.extend(layout.iter().map(|(_, name)| name.as_str()));
    }
    wanted.sort_unstable();
    let refs_ok = refs(body, &mut secrets).is_some() && {
        secrets.sort_unstable();
        secrets == wanted
    };
    if !refs_ok
        || body.pointer("/properties/configuration/secrets").is_some()
        || screened
            .pointer("/properties/template/volumes")
            .is_some_and(|v| {
                !v.as_array().is_some_and(|volumes| {
                    volumes.iter().all(|volume| {
                        let kind = volume.get("storageType").and_then(Value::as_str);
                        matches!(kind, Some("AzureFile" | "EmptyDir"))
                            || (install.is_some() && kind == Some("NfsAzureFile"))
                    })
                })
            })
        || !matches!(
            resource_id::parse(writer),
            Some((resource_id::Type::ContainerApp, _))
        )
        || !matches!(
            resource_id::parse(environment),
            Some((resource_id::Type::ManagedEnvironment, _))
        )
        || !body.get("properties").is_some_and(Value::is_object)
        || !body
            .pointer("/properties/configuration")
            .is_none_or(Value::is_object)
        || !body.get("tags").is_none_or(|t| {
            t.as_object()
                .is_some_and(|t| !t.keys().any(|k| k.eq_ignore_ascii_case(aca::OWNER_TAG)))
        })
    {
        return Err(launch());
    }
    // The key goes only to a writer whose seed, sealed with this very
    // original, is already published for it: the intent binds that seed.
    let staged = match seed::published(ops, handoff, &intent.operation_id) {
        Ok(manifest) if manifest.destination.writer.eq_ignore_ascii_case(writer) => manifest,
        Ok(_) => return Err(launch()),
        Err(e) if e.code == "seed_handoff_unpublished" => return Err(unstaged()),
        Err(e) => return Err(e),
    };
    // Everything above only reads; nothing is recorded, written or sent
    // unless the caller still holds the operation's claim.
    ops.holds(&intent.operation_id, fence)?;
    let key = ops.name(&intent.operation_id, INTENT);
    if let Some(approval) = approved
        && (&approval.fence != fence
            || install.is_none()
            || !seed::install::can_dispatch(&ops.journal(&intent.operation_id)?, &staged, fence))
    {
        return Err(install_unproven());
    }
    let bootstrap = if install.is_some() && ops.get(&key)?.is_none() {
        seed::storage::verify(ops, &profile, intent)?;
        // A cancelled reservation must not acquire a new uncertain step.
        // An existing intent still needs read-only reconciliation.
        let pending = pending_validator(deployments, intent)?;
        if let Some(expected) = approved
            && (expected.validator != pending
                || ops.delivered(&intent.operation_id)?.credential_id != pending.validator)
        {
            return Err(install_unproven());
        }
        seed::check_installer_storage(&profile, writer, |id| arm.storage(id))?;
        let identity = installer_identity(ops, &loaded, &profile, body)?;
        let bound = runtime::bind(ops, &intent.operation_id, &identity)?;
        arm.associate(&writer_url(writer)?, &identity)?;
        // A management read can outlive the reservation. Rendering files
        // commits reader trust, so check before it as well as before authorize.
        let check = || {
            seed::storage::verify(ops, &profile, intent)?;
            let (_, snapshot) = candidate_seed(ops, deployments.objects(), intent)?;
            check_validator(ops, &snapshot, intent, &pending)?;
            ops.holds(&intent.operation_id, fence)
        };
        check()?;
        let files = custody.writer_files(ops, &bound)?;
        check()?;
        Some((files, bound, pending))
    } else {
        None
    };
    let (step, settled) = match bundle_name {
        None => (None, false),
        Some(_) => {
            match seed::install::authorize(
                ops,
                fence,
                &intent.operation_id,
                &staged.destination.writer,
                &staged.receipt,
            )? {
                Decision::Dispatch(n) | Decision::Reconcile(n) => (Some(n), false),
                Decision::Settled(n) => (Some(n), true),
            }
        }
    };
    let bundle = bundle_name
        .as_ref()
        .map(|_| seed::install::bundle(ops, handoff, &intent.operation_id))
        .transpose()?;
    let owner = format!("{}:{}", aca::OWNER_TAG, intent.tenant_id);
    let url = writer_url(writer)?;
    let record = serde_json::to_vec(&json!({
        "schema": SCHEMA,
        "deployment_id": deployment,
        "operation_id": intent.operation_id,
        "tenant_id": intent.tenant_id,
        "request_digest": intent.request_digest,
        "writer": writer,
        "environment": environment,
        "config_digest": digest::config_digest(body),
        "secret_name": name,
        "projected_sha256": original.writer_binding()["projected_sha256"],
        "seed_lineage": staged.receipt.lineage,
        "seed_digest": staged.receipt.database_digest,
        "handoff_destination_digest": staged.destination_digest,
        "bundle_name": bundle_name,
        "bundle_digest": bundle.as_deref().map(sha256_hex),
    }))
    .map_err(|_| mismatch())?;
    let created = bundle_name
        .is_none()
        .then(|| create_action(&intent.operation_id, &record));
    // Once an intent may exist, only read the app back; never resend.
    let reconcile = || {
        if ops.get(&key)?.ok_or_else(unconfirmed)?.0 != record {
            return Err(mismatch());
        }
        match observe(arm, &url).ok_or_else(unconfirmed)? {
            Some(found) if bound(&found, body, writer, &owner, environment, name) => {
                if let (Some(n), Some(bundle)) = (step, bundle.as_deref()) {
                    ops.settle_fenced(
                        &intent.operation_id,
                        fence,
                        n,
                        &seed::install::observed(bundle),
                    )?;
                }
                // A key-only create's own recorded step settles; an intent
                // an earlier binary recorded without one is only read back:
                // no step is recorded for it now.
                if let Some(action) = &created {
                    let journal = ops.journal(&intent.operation_id)?;
                    if let Some(step) = journal
                        .steps
                        .iter()
                        .find(|s| s.action == *action && s.outcome == StepOutcome::Uncertain {})
                    {
                        ops.settle_fenced(
                            &intent.operation_id,
                            fence,
                            step.sequence,
                            NAMES_PRESENT,
                        )?;
                    }
                }
                Ok(Delivery::NamesPresent)
            }
            Some(_) => Err(target()),
            None => Err(unconfirmed()),
        }
    };
    if ops.get(&key)?.is_some() {
        return reconcile();
    }
    if settled || (install.is_some() && bootstrap.is_none()) {
        return Err(unconfirmed());
    }
    if observe(arm, &url).ok_or_else(target)?.is_some() {
        return Err(target());
    }
    let recheck = |pending: &projection::Pending| {
        seed::storage::verify(ops, &profile, intent)?;
        let (recorded, snapshot) = candidate_seed(ops, deployments.objects(), intent)?;
        if recorded != staged.receipt.seed() {
            return Err(mismatch());
        }
        if approved.is_some() {
            let journal = ops.journal(&intent.operation_id)?;
            if !admin::pending_create(&snapshot, intent)
                || ops.delivered(&intent.operation_id)?.credential_id != pending.validator
                || journal.steps.len() != 2
                || !seed::install::can_dispatch(&journal, &staged, fence)
            {
                return Err(install_unproven());
            }
        }
        check_validator(ops, &snapshot, intent, pending)?;
        ops.holds(&intent.operation_id, fence)
    };
    if let Some((_, bound, pending)) = &bootstrap {
        candidate_seed(ops, deployments.objects(), intent)?;
        // The targets are the writer's, but publication uses the administrator's identity.
        let connect_as_admin = |target: &cloud_backup::Target| {
            connect(&cloud_backup::Target {
                client_id: client_id.clone(),
                ..target.clone()
            })
        };
        ops.holds(&intent.operation_id, fence)?;
        let sets = connect_as_admin(&bound.archive)?;
        ops.holds(&intent.operation_id, fence)?;
        let (store, prefix) = connect_as_admin(&bound.control)?.coordination();
        let (_, snapshot) = candidate_seed(ops, deployments.objects(), intent)?;
        check_validator(ops, &snapshot, intent, pending)?;
        let publisher = projection::Publisher::new(
            deployments.objects().clone(),
            store,
            format!("{prefix}{}", runtime::CONTROL_OBJECT),
            runtime::S_CTL_MS,
        )
        .map_err(invalid)?;
        establish_authority(
            ops,
            deployments.objects(),
            &sets,
            fence,
            intent,
            &seed::install::installation_id(intent),
            &intent.tenant_id,
        )?;
        // The backend polls synchronously on startup. Publish only a pending
        // witness, under the unresolved install, before consuming the one PUT.
        let check = |snapshot: &Snapshot| {
            check_validator(ops, snapshot, intent, pending)?;
            ops.holds(&intent.operation_id, fence)
        };
        let wall = crate::server::serve_mode::unix_ms;
        if approved.is_some() {
            publisher.bootstrap_pending(&intent.tenant_id, pending, wall, check)?;
        } else {
            publisher.publish_checked(&intent.tenant_id, Some(pending), wall, check)?;
        }
        recheck(pending)?;
    }
    // A key-only create is a fenced journal step before its intent exists,
    // as an installer's install is, so the sealing journal CAS orders the
    // two: a seal that closed the journal first ends this delivery
    // (`operation_terminal`) before any intent or request, and one after
    // finds the step unresolved. An unresolved step without an intent sent
    // nothing (the create follows only a created intent); a settled one
    // without it is not ours to repeat.
    if let Some(action) = &created {
        match ops.record_fenced(&intent.operation_id, fence, action)? {
            Decision::Dispatch(_) | Decision::Reconcile(_) => {}
            Decision::Settled(_) => return Err(unconfirmed()),
        }
    }
    if !ops.create(&key, &record)? {
        return reconcile();
    }
    // A replacement or cancellation can win during the intent PUT. Leave
    // that intent consumed: a later caller may only reconcile, never resend.
    if let Some((_, _, pending)) = &bootstrap {
        recheck(pending)?;
    }
    let installer = match (install, bundle.as_deref(), bootstrap.as_ref()) {
        (Some((bundle, token)), Some(bytes), Some((files, _, _))) => Launch::Installer {
            bundle,
            bytes,
            token,
            files,
        },
        (None, None, None) => Launch::KeyOnly,
        _ => return Err(unconfirmed()),
    };
    match original.create_writer(arm, url, body, name, installer, &owner) {
        Ok(reply) if (200..300).contains(&reply.status) => Ok(Delivery::Dispatched),
        _ => Err(unconfirmed()),
    }
}

pub(in crate::server::tenant_provisioning) fn reader_trust(
    deployments: &Deployments,
    intent: &Intent,
) -> Result<Value, ApiError> {
    let ops = deployments.ops();
    let loaded = ops.load(&intent.operation_id)?;
    if loaded.intent != *intent {
        return Err(mismatch());
    }
    let profile = aca::Profile::resolve(&loaded)?;
    let body = profile
        .installer_body(&intent.operation_id)
        .ok_or_else(launch)?;
    seed::storage::verify(ops, &profile, intent)?;
    let bound = bound_installer(ops, &loaded, &profile, body)?;
    let files = deployments.custody()?.writer_files(ops, &bound)?;
    let bundle = files
        .iter()
        .find(|file| file.filename == runtime::VERIFY)
        .ok_or_else(launch)?;
    serde_json::from_slice(&bundle.bytes).map_err(|_| launch())
}

pub(super) fn bound_installer(
    ops: &Operations,
    loaded: &Loaded,
    profile: &aca::Profile,
    body: &Value,
) -> Result<runtime::BoundWriter, ApiError> {
    let identity = installer_identity(ops, loaded, profile, body)?;
    runtime::bind(ops, &loaded.intent.operation_id, &identity)
}

/// The retained writer identity the installer body declares.
fn installer_identity(
    ops: &Operations,
    loaded: &Loaded,
    profile: &aca::Profile,
    body: &Value,
) -> Result<crate::server::tenant_provisioning::reader_inputs::Identity, ApiError> {
    let archive = archive_target::writer(ops, loaded, profile)?;
    let ids = body
        .pointer("/identity/userAssignedIdentities")
        .and_then(Value::as_object)
        .ok_or_else(launch)?;
    archive
        .writer_identities
        .into_iter()
        .find(|i| ids.keys().any(|id| id.eq_ignore_ascii_case(&i.resource_id)))
        .ok_or_else(launch)
}

/// Verify a consumed installer intent against the retained original. A
/// submission retry may verify it but must never re-stage or re-send it.
pub(in crate::server::tenant_provisioning) fn recorded_installer(
    deployments: &Deployments,
    loaded: &Loaded,
    profile: &aca::Profile,
) -> Result<KeyProvenance, ApiError> {
    let ops = deployments.ops();
    let original = deployments
        .custody()?
        .original(ops, loaded, profile, None)?;
    let op = &loaded.intent.operation_id;
    let evidence = provenance(ops, deployments.handoff()?, op, &original.writer)?
        .ok_or_else(install_unproven)?;
    if (!evidence.pending_install && evidence.unresolved_install.is_none())
        || original.writer_binding()["projected_sha256"] != evidence.projected_sha256
    {
        return Err(provenance_unproven());
    }
    Ok(evidence)
}

/// Refresh only an existing Pending admission. An unresolved delivery can
/// be reconciled by a bound GET, never by invoking the dispatch path.
pub(in crate::server::tenant_provisioning) fn refresh_pending(
    deployments: &Deployments,
    intent: &Intent,
    client_id: Option<String>,
    connect: impl FnOnce(&cloud_backup::Target) -> Result<cloud_backup::Sets, ApiError>,
    readback: impl FnOnce(&KeyProvenance) -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    let op = &intent.operation_id;
    let ops = deployments.ops();
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    else {
        return Err(launch());
    };
    let deployment = target.deployment_id.as_deref().ok_or_else(launch)?;
    let (loaded, profile, _) = archive_target::linked_writer(ops, deployment)?;
    if loaded.intent != *intent {
        return Err(mismatch());
    }
    profile.require_bound_creates(op)?;
    let fence = admin::seed_fence(ops, op)?;
    ops.holds(op, &fence)?;
    let acknowledged = ops.delivered(op)?;
    let pending = pending_validator(deployments, intent)?;
    if acknowledged.credential_id != pending.validator {
        return Err(mismatch());
    }
    let body = profile.installer_body(op).ok_or_else(launch)?;
    let bound = bound_installer(ops, &loaded, &profile, body)?;
    let mut target = bound.control;
    target.client_id = client_id;
    let (store, prefix) = connect(&target)?.coordination();
    let publisher = projection::Publisher::new(
        deployments.objects().clone(),
        store,
        format!("{prefix}{}", runtime::CONTROL_OBJECT),
        runtime::S_CTL_MS,
    )
    .map_err(invalid)?;
    publisher
        .renew_pending(
            &intent.tenant_id,
            &pending,
            crate::server::serve_mode::unix_ms,
            |snapshot| {
                if !admin::pending_create(snapshot, intent) {
                    return Err(install_unproven());
                }
                let evidence = recorded_installer(deployments, &loaded, &profile)?;
                if evidence.seed.lineage != pending.lineage {
                    return Err(install_unproven());
                }
                if let Some((step, observation)) = &evidence.unresolved_install {
                    check_validator(ops, snapshot, intent, &pending)?;
                    ops.holds(op, &fence)?;
                    readback(&evidence)?;
                    // A slow GET may span a cancellation or a change to
                    // custody. Never settle a different step by sequence.
                    let (state, _) = deployments.objects().read()?;
                    if !admin::pending_create(&state, intent) || ops.delivered(op)? != acknowledged
                    {
                        return Err(install_unproven());
                    }
                    check_validator(ops, &state, intent, &pending)?;
                    let checked = recorded_installer(deployments, &loaded, &profile)?;
                    if checked.delivery_digest != evidence.delivery_digest
                        || (!checked.pending_install
                            && checked.unresolved_install != evidence.unresolved_install)
                    {
                        return Err(install_unproven());
                    }
                    ops.settle_fenced(op, &fence, *step, observation)?;
                    let current = recorded_installer(deployments, &loaded, &profile)?;
                    if !current.pending_install
                        || current.delivery_digest != evidence.delivery_digest
                    {
                        return Err(install_unproven());
                    }
                }
                if ops.delivered(op)? != acknowledged {
                    return Err(provenance_unproven());
                }
                check_validator(ops, snapshot, intent, &pending)?;
                ops.holds(op, &fence)
            },
        )
        .map(drop)
}

/// What `"ready":"installed"` proves readiness over: the generated
/// installer's create, the archive and control projection its retained
/// launch was delivered (as the controller's identity), and its recorded
/// key delivery. Only [`ready_binding`] builds one.
pub(in crate::server::tenant_provisioning) struct InstalledReady {
    pub(in crate::server::tenant_provisioning) loaded: Loaded,
    pub(in crate::server::tenant_provisioning) archive: cloud_backup::Target,
    pub(in crate::server::tenant_provisioning) control: cloud_backup::Target,
    pub(in crate::server::tenant_provisioning) provenance: KeyProvenance,
}

/// The stores readiness may contact for `operation`'s writer `writer_app`
/// and validator `validator`, with no operator file: exactly the archive
/// and control projection the create's generated encrypted installer was
/// delivered, rebound from its authenticated retained launch
/// ([`bound_installer`]) with the controller's `client_id` in place of the
/// writer's, as [`deliver`] and [`refresh_pending`] reach them. Only a
/// create linked to its deployment whose launch is that installer, still
/// held by the claim that seeded it, with this validator its acknowledged
/// live read-only candidate, and its key delivery to exactly this writer
/// recorded against the original and the same seed lineage. Reads the
/// controller's records only; neither tenant target is opened here.
pub(in crate::server::tenant_provisioning) fn ready_binding(
    deployments: &Deployments,
    operation: &str,
    writer_app: &str,
    validator: &str,
    client_id: Option<String>,
) -> Result<InstalledReady, ApiError> {
    let ops = deployments.ops();
    let loaded = ops.load(operation)?;
    let intent = &loaded.intent;
    let Payload::Create {
        archive_target: target,
        ..
    } = &intent.payload
    else {
        return Err(invalid("only a create operation proves readiness"));
    };
    let deployment = target
        .as_ref()
        .and_then(|target| target.deployment_id.as_deref())
        .ok_or_else(installer_unbound)?;
    let (linked, profile, _) = archive_target::linked_writer(ops, deployment)?;
    if linked.intent != *intent {
        return Err(mismatch());
    }
    let body = profile
        .installer_body(operation)
        .ok_or_else(installer_unbound)?;
    profile.require_bound_creates(operation)?;
    let fence = admin::seed_fence(ops, operation)?;
    ops.holds(operation, &fence)?;
    let acknowledged = ops.delivered(operation)?;
    let pending = pending_validator(deployments, intent)?;
    if validator != pending.validator || acknowledged.credential_id != pending.validator {
        return Err(conflict(
            "validator_unbound",
            "the validator is not this operation's acknowledged, live read-only candidate credential",
        ));
    }
    let mut provenance = recorded_installer(deployments, &linked, &profile)?;
    if !provenance.writer.eq_ignore_ascii_case(writer_app) {
        return Err(provenance_unproven());
    }
    if !provenance.pending_install || provenance.seed.lineage != pending.lineage {
        return Err(install_unproven());
    }
    provenance.ready_claim = Some((fence, acknowledged));
    let bound = bound_installer(ops, &linked, &profile, body)?;
    let (mut archive, mut control) = (bound.archive, bound.control);
    archive.client_id = client_id.clone();
    control.client_id = client_id;
    Ok(InstalledReady {
        loaded: linked,
        archive,
        control,
        provenance,
    })
}

fn installer_unbound() -> ApiError {
    conflict(
        "ready_installer_unbound",
        "only a generated encrypted installer's create proves readiness from its retained binding",
    )
}

/// Credential issuance is a separate administrator action: never mint and
/// discard the customer's one-time token to get a writer started.
pub(in crate::server::tenant_provisioning) fn pending_validator(
    deployments: &Deployments,
    intent: &Intent,
) -> Result<projection::Pending, ApiError> {
    let ops = deployments.ops();
    let (seed, snapshot) = candidate_seed(ops, deployments.objects(), intent)?;
    if snapshot.writer_profile(&intent.tenant_id).is_some()
        || first_writer::started(&ops.journal(&intent.operation_id)?)
    {
        return Err(launch());
    }
    let pending = projection::Pending {
        operation_id: intent.operation_id.clone(),
        audience: runtime::audience(&intent.tenant_id),
        lineage: seed.lineage,
        validator: ops
            .delivery(&intent.operation_id)?
            .ok_or_else(|| {
                conflict(
                    "validator_unbound",
                    "publish a read-only candidate before installing the writer",
                )
            })?
            .credential_id,
    };
    check_validator(ops, &snapshot, intent, &pending)?;
    Ok(pending)
}

fn check_validator(
    ops: &Operations,
    snapshot: &Snapshot,
    intent: &Intent,
    pending: &projection::Pending,
) -> Result<(), ApiError> {
    let grant = validator_bound(
        ops,
        snapshot,
        intent,
        &pending.validator,
        pending.lineage,
        crate::server::serve_mode::unix_ms(),
    )?;
    check_installer_grant(snapshot, intent, &grant)
}

pub(in crate::server::tenant_provisioning) fn check_installer_ops(
    ops: credentials::GrantOps,
) -> Result<(), ApiError> {
    if !ops.allows(credentials::Op::Read) || !ops.allows_only(projection::READ_ONLY) {
        return Err(conflict(
            "pending_validation_read_only",
            "the installer requires read and permits only search and graph_read in addition",
        ));
    }
    Ok(())
}

pub(in crate::server::tenant_provisioning) fn check_installer_grant(
    snapshot: &Snapshot,
    intent: &Intent,
    grant: &credentials::Grant,
) -> Result<(), ApiError> {
    check_installer_ops(grant.operations())?;
    snapshot.admit(&intent.tenant_id)
}

pub(in crate::server::tenant_provisioning) fn install_unproven() -> ApiError {
    conflict(
        "seed_install_unproven",
        "the writer's seed install is not recorded under the operation's claim and settled to its delivered bundle",
    )
}

pub(in crate::server::tenant_provisioning) fn provenance_unproven() -> ApiError {
    conflict(
        "seed_key_provenance_unproven",
        "the encrypted writer's key delivery is not proven bound to its published seed and live app",
    )
}

/// What readiness needs of an encrypted create's writer: the recorded key
/// delivery of exactly this operation, tenant and writer, the seed it binds
/// still published and verifying for that writer, and the retained launch
/// the live app must still carry with its exact secret inventory. Only
/// [`provenance`] builds one. It proves the delivered key belongs to the
/// published seed, never that the seed is installed in the writer's mount
/// (OD-002) nor which bytes the writer received.
pub(in crate::server::tenant_provisioning) struct KeyProvenance {
    operation_id: String,
    writer: String,
    profile: aca::Profile,
    owner: String,
    environment: String,
    secret_name: String,
    /// For a generated installer's create: the exact completion receipt
    /// its writer must report for the authorized install.
    completion: Option<Vec<u8>>,
    /// Only the installed REST mode derives its stores under this claim.
    ready_claim: Option<(Fence, Delivered)>,
    pending_install: bool,
    unresolved_install: Option<(u64, String)>,
    pub(in crate::server::tenant_provisioning) settled_install: bool,
    pub(in crate::server::tenant_provisioning) delivery_digest: String,
    pub(in crate::server::tenant_provisioning) projected_sha256: String,
    pub(in crate::server::tenant_provisioning) seed: Seed,
}

impl KeyProvenance {
    pub(in crate::server::tenant_provisioning) fn installed_readiness(&self) -> bool {
        self.ready_claim.is_some()
    }

    pub(in crate::server::tenant_provisioning) fn check_ready_claim(
        &self,
        ops: &Operations,
        snapshot: &Snapshot,
        intent: &Intent,
    ) -> Result<(), ApiError> {
        if !admin::pending_create(snapshot, intent) {
            return Err(proof_refused());
        }
        if let Some((fence, acknowledged)) = &self.ready_claim {
            let op = &self.operation_id;
            if ops.delivered(op)? != *acknowledged
                || !ops
                    .get(&ops.name(op, INTENT))?
                    .is_some_and(|(raw, _)| sha256_hex(&raw) == self.delivery_digest)
            {
                return Err(provenance_unproven());
            }
            ops.holds(op, fence)?;
        }
        Ok(())
    }

    pub(in crate::server::tenant_provisioning) fn check_storage(
        &self,
        read: impl FnOnce(&str) -> Result<Option<Value>, String>,
    ) -> Result<(), ApiError> {
        seed::check_installer_storage(&self.profile, &self.writer, read)
    }

    /// The retained, value-free launch against which ARM revisions are projected.
    pub(in crate::server::tenant_provisioning) fn body(&self) -> &Value {
        &self.profile.bodies()[&self.writer]
    }

    pub(in crate::server::tenant_provisioning) fn read_bound_writer(
        &self,
        directory: &std::path::Path,
        client_id: Option<String>,
    ) -> Result<(), ApiError> {
        let client = crate::server::tenant_provisioning::worker::delivery_arm(
            client_id,
            directory,
            &self.operation_id,
            &self.writer,
            self.body(),
        )?;
        self.read_writer(&client.key_delivery(&self.owner)?)
    }

    pub(in crate::server::tenant_provisioning) fn read_writer(
        &self,
        transport: &dyn Transport,
    ) -> Result<(), ApiError> {
        let url = writer_url(&self.writer)?;
        let app = observe(transport, &url).flatten().ok_or_else(unconfirmed)?;
        if !self.observed(&app) {
            return Err(target());
        }
        Ok(())
    }

    /// This provenance is `operation_id`'s, for writer `writer_app` and
    /// the journaled `seed`.
    pub(in crate::server::tenant_provisioning) fn binds(
        &self,
        operation_id: &str,
        writer_app: &str,
        seed: &Seed,
    ) -> bool {
        self.operation_id == operation_id
            && self.writer.eq_ignore_ascii_case(writer_app)
            && self.seed == *seed
    }

    /// The completion receipt (exact bytes) and database lineage the live
    /// writer must report, for a create with a generated installer.
    pub(in crate::server::tenant_provisioning) fn completion(&self) -> Option<(&[u8], u64)> {
        self.completion
            .as_deref()
            .map(|bytes| (bytes, self.seed.lineage))
    }

    /// The live readback `app` is the delivered writer on its retained
    /// launch, naming exactly the delivered secrets.
    pub(in crate::server::tenant_provisioning) fn observed(&self, app: &Value) -> bool {
        bound(
            app,
            self.body(),
            &self.writer,
            &self.owner,
            &self.environment,
            &self.secret_name,
        )
    }
}

/// The key provenance of `operation_id`'s writer `writer_app`: `None` for
/// a create whose seed is unencrypted; for an encrypted one, its recorded
/// key delivery read back against the retained create and launch and the
/// published seed handoff (re-verified), else `seed_key_provenance_unproven`
/// (or the handoff's own verification refusal). Read-only.
pub(in crate::server::tenant_provisioning) fn provenance(
    ops: &Operations,
    handoff: &seed::Handoff,
    operation_id: &str,
    writer_app: &str,
) -> Result<Option<KeyProvenance>, ApiError> {
    let loaded = ops.load(operation_id)?;
    let profile = aca::Profile::resolve(&loaded)?;
    if profile.seed_key_version().is_none() {
        return Ok(None);
    }
    let intent = &loaded.intent;
    seed::storage::verify(ops, &profile, intent)?;
    let raw = ops
        .get(&ops.name(operation_id, INTENT))?
        .ok_or_else(provenance_unproven)?
        .0;
    let record = serde_json::from_slice::<UniqueJson>(&raw)
        .map_err(|_| provenance_unproven())?
        .0;
    let text = |k: &str| record.get(k).and_then(Value::as_str).unwrap_or_default();
    let writer = text("writer");
    let body = profile
        .bodies()
        .get(writer)
        .ok_or_else(provenance_unproven)?;
    let environment = match environments(body)[..] {
        [one] => one,
        _ => return Err(provenance_unproven()),
    };
    let reference = aca::seed_key_reference(operation_id)?;
    let secret_name = reference.split_once('@').ok_or_else(provenance_unproven)?.0;
    if text("schema") != SCHEMA
        || !matches!(&intent.payload, Payload::Create { archive_target: Some(target), .. }
            if target.deployment_id.as_deref() == Some(text("deployment_id")))
        || !is_hex(text("projected_sha256"), 64)
        || text("operation_id") != intent.operation_id
        || text("tenant_id") != intent.tenant_id
        || text("request_digest") != intent.request_digest
        || !writer.eq_ignore_ascii_case(writer_app)
        || text("environment") != environment
        || text("config_digest") != digest::config_digest(body)
        || text("secret_name") != secret_name
    {
        return Err(provenance_unproven());
    }
    let manifest = match seed::published(ops, handoff, operation_id) {
        Ok(manifest) => manifest,
        Err(e) if e.code == "seed_handoff_unpublished" => return Err(provenance_unproven()),
        Err(e) => return Err(e),
    };
    // A generated installer's bundle must be the one recorded: rebuilt from
    // the published seed, it hashes to the recorded digest.
    let bundle_name = match aca::seed_install_operation(body) {
        None => None,
        Some(op) if op == operation_id => {
            Some(aca::seed_bundle_name(&op).ok_or_else(provenance_unproven)?)
        }
        Some(_) => return Err(provenance_unproven()),
    };
    let rebuilt = match &bundle_name {
        None => None,
        Some(_) => Some(seed::install::bundle(ops, handoff, operation_id)?),
    };
    let bundle_digest = rebuilt.as_deref().map(sha256_hex);
    if record.get("bundle_name") != Some(&json!(bundle_name))
        || record.get("bundle_digest") != Some(&json!(bundle_digest))
    {
        return Err(provenance_unproven());
    }
    if !manifest.destination.writer.eq_ignore_ascii_case(writer)
        || record.get("seed_lineage") != Some(&json!(manifest.receipt.lineage))
        || text("seed_digest") != manifest.receipt.database_digest
        || text("handoff_destination_digest") != manifest.destination_digest
    {
        return Err(provenance_unproven());
    }
    // The install was authorized under the operation's claim: readiness
    // must then observe exactly its completion from the live writer. The
    // step's ARM settlement is delivery evidence only and is not required
    // (the writer may report its completion before any readback).
    let (completion, settled_install, pending_install, unresolved_install) = match &rebuilt {
        None => (None, false, false, None),
        Some(bundle) => {
            let journal = ops.journal(operation_id)?;
            let completion = seed::install::expected_completion(
                &journal,
                operation_id,
                writer,
                &manifest.receipt,
                bundle,
            )
            .ok_or_else(install_unproven)?;
            let settled =
                seed::install::settled(&journal, operation_id, writer, &manifest.receipt, bundle);
            (
                Some(completion),
                settled && journal.closed,
                settled && !journal.closed,
                seed::install::unresolved(&journal, operation_id, writer, &manifest.receipt)
                    .map(|step| (step, seed::install::observed(bundle))),
            )
        }
    };
    Ok(Some(KeyProvenance {
        completion,
        ready_claim: None,
        pending_install,
        unresolved_install,
        settled_install,
        delivery_digest: sha256_hex(&raw),
        projected_sha256: text("projected_sha256").to_owned(),
        operation_id: intent.operation_id.clone(),
        writer: writer.to_owned(),
        owner: format!("{}:{}", aca::OWNER_TAG, intent.tenant_id),
        environment: environment.to_owned(),
        profile,
        secret_name: secret_name.to_owned(),
        seed: manifest.receipt.seed(),
    }))
}

/// A fresh inert startup token (W-AUTH): 32 CSPRNG bytes as 64 lowercase
/// hex, independent of the key and the bundle. Minted only for the one
/// create, never returned, logged, stored or derivable afterwards.
fn startup_token() -> Result<String, ApiError> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut bytes = Bytes([0; 32]);
    getrandom::fill(&mut bytes.0).map_err(|_| refused())?;
    let mut token = String::with_capacity(64);
    for byte in bytes.0 {
        token.push(char::from(DIGITS[usize::from(byte >> 4)]));
        token.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    Ok(token)
}

enum Launch<'a> {
    KeyOnly,
    Installer {
        bundle: &'a str,
        bytes: &'a [u8],
        token: &'a str,
        files: &'a [runtime::FileProjection; 5],
    },
    Successor {
        token: &'a str,
        files: &'a [runtime::FileProjection; 6],
        confirm: &'a dyn Fn() -> Result<(), ApiError>,
    },
}

impl Original {
    /// The only value-bearing request: shaped in memory from the retained
    /// body and handed to `arm` once. Never returned, logged or stored. A
    /// generated installer's create also carries its bundle and a freshly
    /// minted startup token for its writer.
    fn create_writer(
        &self,
        arm: &dyn Transport,
        url: Url,
        body: &Value,
        name: &str,
        launch: Launch<'_>,
        owner: &str,
    ) -> Result<Reply, ApiError> {
        let mut body = body.clone();
        body["tags"][aca::OWNER_TAG] = json!(owner);
        let mut secrets = vec![json!({"name": name, "value": "0".repeat(64)})];
        let (token, files, confirm): (_, &[runtime::FileProjection], _) = match launch {
            Launch::KeyOnly => (None, &[], None),
            Launch::Installer {
                bundle,
                bytes,
                token,
                files,
            } => {
                let value = std::str::from_utf8(bytes).map_err(|_| refused())?;
                secrets.push(json!({"name": bundle, "value": value}));
                (Some(token), files, None)
            }
            Launch::Successor {
                token,
                files,
                confirm,
            } => (Some(token), files, Some(confirm)),
        };
        let token_index = token.map(|name| {
            let index = secrets.len();
            secrets.push(json!({"name": name, "value": "0".repeat(64)}));
            index
        });
        for file in files {
            let value = std::str::from_utf8(&file.bytes).map_err(|_| refused())?;
            secrets.push(json!({"name": file.secret_name, "value": value}));
        }
        // Size the buffer first so serialization never reallocates a value.
        body["properties"]["configuration"]["secrets"] = Value::Array(secrets);
        let size = serde_json::to_vec(&body).map_err(|_| refused())?.len();
        let mut encoded = self.encoded();
        let value = String::from_utf8(encoded.to_vec()).map_err(|_| refused());
        crate::crypto::wipe(&mut encoded);
        let wipe = |body: &mut Value| {
            for at in std::iter::once(0).chain(token_index) {
                if let Value::String(value) =
                    body["properties"]["configuration"]["secrets"][at]["value"].take()
                {
                    crate::crypto::wipe(&mut value.into_bytes());
                }
            }
        };
        body["properties"]["configuration"]["secrets"][0]["value"] = Value::String(value?);
        if let Some(index) = token_index {
            let token = match startup_token() {
                Ok(token) => token,
                Err(e) => {
                    wipe(&mut body);
                    return Err(e);
                }
            };
            // Never the key's value (a 2^-256 event, refused all the same).
            let secrets = &mut body["properties"]["configuration"]["secrets"];
            let distinct = secrets[0]["value"].as_str() != Some(&token);
            secrets[index]["value"] = Value::String(token);
            if !distinct {
                wipe(&mut body);
                return Err(refused());
            }
        }
        let mut bytes = Vec::with_capacity(size);
        let written = serde_json::to_writer(&mut bytes, &body);
        wipe(&mut body);
        if written.is_err() {
            crate::crypto::wipe(&mut bytes);
            return Err(refused());
        }
        let mut request = Request::new(Method::PUT, url);
        request.headers_mut().insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
        *request.body_mut() = Some(bytes.into());
        arm.send(request, confirm)
    }
}
