//! design-tenant-provisioning EPIC-008: the Azure Resource Manager adapter
//! behind the [`Arm`] port, for `Microsoft.App` at api-version
//! [`API_VERSION`]. The control worker builds it only after every gate
//! passes ([`super::worker::production_arm`]); production binds creates
//! only behind a live RBAC isolation proof of the provisioning resource
//! group ([`super::aca::isolation`]) and pins the token's object ID to the
//! proven actuator, so a bound create's `createdBy` check identifies this
//! dispatch except against the declared trusted administrators.
//!
//! Safety, in the order the checks run:
//! - every new call is refused before any token or request, except a
//!   create on an adapter bound to one operation
//!   ([`ArmClient::with_bound_creates`]) at that operation's own derived
//!   app name ([`aca::bound_app_name`]); unbound adapters send only GETs
//!   (token, reads and polls of persisted handles). A bound create sends
//!   exactly one tagged PUT, is never retried, and any uncertain reply
//!   keeps a pollable handle rather than settling. Readback of a bound app
//!   counts as ours only when ARM's `systemData.createdBy` is our own
//!   principal, so an app created by anyone else at that name is never
//!   adopted (residual: such a race is detected, not prevented, and stays
//!   unknown for an operator).
//!   The local checks still run first, in order: a mapped, non-singleton
//!   container app (an app listed stop-only, with no body, may only be
//!   stopped), and for a create or update exactly the profile body whose
//!   digest the driver asked for, plus the owner tag;
//! - any other new create is refused (`create_primitive_unproven`, or
//!   `create_name_unbound` on a bound adapter) after these local checks and before any token or request: a live test found ACA
//!   updated an existing app despite `If-None-Match: *`, so a pre-read 404
//!   followed by a PUT is not create-only. Create handles persisted earlier
//!   still poll;
//! - a new update is likewise refused (`update_fence_unproven`) after the
//!   local checks and before any token or request: no conditional update
//!   (If-Match/ETag) is proven for ACA, so a replacement between the
//!   owner-check GET and the PUT would be overwritten and tagged ours,
//!   and readback could not detect it. Update handles persisted earlier
//!   still poll;
//! - a new delete or stop is likewise refused (`delete_fence_unproven`,
//!   `stop_fence_unproven`) before any token or request: no ownership fence
//!   binding the owner-check GET to the DELETE or the revision
//!   deactivations is proven for ACA (the REST references document no
//!   conditional headers for them, which proves nothing either way), so a
//!   replacement in between could be deleted or stopped. Delete and stop
//!   handles persisted earlier still poll, read-only;
//! - the managed identity token for `https://management.azure.com/` goes
//!   only to URLs under the configured base; redirects are not followed, a
//!   monitor or next-page URL elsewhere is never called;
//! - a revision inventory holds only the app's own revisions, read along
//!   its own list: a listed name or ID of another resource, or a next page
//!   off that list, leaves it incomplete, so it proves no stop;
//! - resource readbacks require the requested ARM ID, and all JSON
//!   observations reject duplicate keys: ambiguous or mis-bound status
//!   cannot settle a previously admitted mutation. Even an exact terminal
//!   readback is not proof that its old principal cannot submit new writes;
//! - [`ArmError::Refused`] means nothing mutating took effect; anything
//!   uncertain is [`ArmError::Unknown`].
//!
//! Operation handles are self-contained (a restart resumes from the string
//! alone); [`Handle`] documents their grammar.
use super::aca::evidence::providers::RunningReplica;
use super::aca::{self, Arm, ArmError, Call, OWNER_TAG, Observed, Poll, Revision, Revisions, Verb};
use super::resource_id::{self, Type};
use super::seed::custody::delivery::{KeyProvenance, Successor};
use super::{digest, invalid, is_hex, text};
use crate::server::ApiError;
use crate::server::cloud_backup::azure::{self, IdentitySource, ManagementCredential};
use crate::server::freshness_clock;
use crate::server::unique_json::UniqueJson;
use reqwest::Url;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) mod observer;

/// The public-cloud management endpoint.
const BASE: &str = "https://management.azure.com";
/// The `Microsoft.App` api-version of every URL the adapter builds.
const API_VERSION: &str = "2026-07-01";
/// Frozen interpretation of pre-envelope handles, independent of future defaults.
const LEGACY_API_VERSION: &str = "2026-07-01";
/// Observation policy, not a provider SLA or permission to retry a mutation.
const POLL_BUDGET_MS: u64 = 1_800_000;
/// The most of any response body read: a resource or one revision page.
const BODY_MAX: u64 = 4 * 1024 * 1024;
/// The most revision pages one inventory reads; more is incomplete.
const MAX_PAGES: usize = 20;
/// The configuration digest of a resource without a profile body: never a
/// SHA-256 hex digest, so it matches nothing.
const UNMAPPED: &str = "unmapped";
/// The longest error code kept (as `aca.rs` keeps them).
const CODE_MAX: usize = 128;
/// The longest revision name addressed.
pub(super) const NAME_MAX: usize = 128;
/// The ARM resource type of a listed revision.
const REVISION_TYPE: &str = "Microsoft.App/containerApps/revisions";
/// ITEM-010: the pinned `Microsoft.ManagedIdentity` api-version of the one
/// identity read before a new secret-bearing create, and the ARM resource
/// type it must answer with.
const IDENTITY_API_VERSION: &str = "2023-01-31";
const IDENTITY_TYPE: &str = "Microsoft.ManagedIdentity/userAssignedIdentities";
/// The refusal of a new secret-bearing create whose declared identity
/// was not proven mapped ([`ArmClient::associated`]).
const ASSOCIATION_UNPROVEN: &str = "identity_association_unproven";

const ASYNC: &str = "async:";
const LOCATION: &str = "location:";
const RESOURCE: &str = "resource:";
const UPDATE: &str = "update:";
const ABSENT: &str = "absent:";
const STOP: &str = "stop:";
const STOP_FAILED: &str = "stop-failed:";
/// Separates an ID from what follows it in one handle: never in a valid
/// resource ID, a SHA-256 hex digest or a sanitized error code.
const AT: char = '@';
/// The length of a configuration digest (SHA-256 hex).
const DIGEST_LEN: usize = 64;
/// The Resource Manager adapter: the desired profile body of every resource
/// it may address, a managed identity for the management audience, and the
/// endpoint its token may go to.
pub(super) struct ArmClient {
    base: Url,
    /// Desired bodies by ASCII-lowercased resource ID.
    bodies: BTreeMap<String, Value>,
    /// ASCII-lowercased container app IDs that may only be stopped, with no
    /// body ([`Self::with_stop_only`]); disjoint from `bodies`.
    stop_only: BTreeSet<String>,
    credential: ManagementCredential,
    http: Client,
    clock: Clock,
    /// The operation whose bound app names this adapter may create
    /// ([`Self::with_bound_creates`]); `None` refuses every new create.
    bound: Option<String>,
    /// The object ID a create's token must carry ([`Self::with_actuator`]).
    actuator: Option<String>,
    /// The tenant reader credential source ([`Self::with_reader_source`]);
    /// `None` refuses every reader secret staging.
    reader_tokens: Option<ReaderTokens>,
    /// Secret values staged for a bound reader app's create, by
    /// ASCII-lowercased resource ID ([`Arm::stage_reader_secrets`]).
    staged: Mutex<BTreeMap<String, Staged>>,
}

/// Nonsecret inputs to the administrator's private reader credential source.
pub(super) struct ReaderRequest<'a> {
    pub(super) operation: &'a str,
    pub(super) tenant: &'a str,
    pub(super) app: &'a str,
    pub(super) body: &'a Value,
    pub(super) files: &'a [super::reader_inputs::SecretFile],
    pub(super) key_ref: Option<&'a str>,
    pub(super) enrollment: Option<super::reader_inputs::CredentialEnrollment<'a>>,
}

use super::seed::custody::reader_token::ReaderCredentials;

pub(super) type ReaderTokens =
    std::sync::Arc<dyn Fn(ReaderRequest<'_>) -> Result<ReaderCredentials, ApiError> + Send + Sync>;

/// The management credential may refresh between the identity GET and PUT.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ManagementSubject {
    pub(super) object: String,
    pub(super) directory: String,
}

fn identity_guid<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    aca::at(value, path).ok()??.as_str().filter(|id| {
        super::reader_inputs::guid(id) && *id != "00000000-0000-0000-0000-000000000000"
    })
}

impl ManagementSubject {
    fn of(token: &str) -> Option<Self> {
        Self::from_claims(&claims(token)?)
    }

    fn from_claims(claims: &Value) -> Option<Self> {
        Some(Self {
            object: identity_guid(claims, &["oid"])?.to_ascii_lowercase(),
            directory: identity_guid(claims, &["tid"])?.to_ascii_lowercase(),
        })
    }

    /// Authenticate the resource and client against an ARM identity GET,
    /// leaving the caller to compare the resulting principal and directory.
    pub(super) fn mapped(found: &Value, identity: &super::reader_inputs::Identity) -> Option<Self> {
        let text = |key| {
            aca::at(found, &[key])
                .ok()
                .flatten()
                .and_then(Value::as_str)
        };
        let guid = |key| identity_guid(found, &["properties", key]);
        if !text("id")?.eq_ignore_ascii_case(&identity.resource_id)
            || !text("type")?.eq_ignore_ascii_case(IDENTITY_TYPE)
            || !guid("clientId")?.eq_ignore_ascii_case(&identity.client_id)
        {
            return None;
        }
        Some(Self {
            object: guid("principalId")?.to_ascii_lowercase(),
            directory: guid("tenantId")?.to_ascii_lowercase(),
        })
    }
}

/// Staged `(name, value)` secrets, wiped on drop. Encrypted readers also
/// bind the PUT to the management subject that checked the workload identity.
struct Staged {
    owner: String,
    values: Vec<(String, String)>,
    subject: Option<ManagementSubject>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        for (_, value) in &mut self.values {
            crate::crypto::wipe(&mut std::mem::take(value).into_bytes());
        }
    }
}

pub(super) fn reader_source_refused() -> ApiError {
    super::conflict(
        "reader_secret_source_unproven",
        "no authorized source materializes a reader's declared secret generation",
    )
}

impl ArmClient {
    /// The adapter for the public-cloud endpoint ([`BASE`]).
    ///
    /// The reader delivery slice: refused (`reader_secret_source_unproven`)
    /// for any body declaring an ACA Secret volume, whether the reader
    /// layout's projections ([`aca::reader_delivery`]) or a malformed or
    /// other one ([`aca::secret_volume`]), so a parse mismatch can never
    /// skip this gate. Its PUT carries no
    /// `configuration.secrets` and no authorized source materializes or
    /// binds that secret generation, so a live dispatch could only run
    /// against secrets of unknown origin and content. Building fails before
    /// any claim, token or request. No writer profile declares a Secret
    /// volume (writers use their environment storage share).
    pub(super) fn new(
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        if bodies.values().any(|body| {
            aca::secret_volume(body) || matches!(aca::reader_delivery(body), Ok(Some(_)))
        }) {
            return Err(reader_source_refused());
        }
        Self::with_base(BASE, bodies, identity, client_id, false)
    }

    /// [`Self::new`] for the writer key delivery transport
    /// ([`Self::key_delivery`]) only: a writer body may also declare the
    /// exact generated seed installer's bundle and startup token volumes
    /// ([`aca::seed_install_operation`]), whose secrets that transport alone
    /// sends. Any other Secret volume is still refused, and the general PUT
    /// path still refuses such a body (no staged source).
    pub(super) fn for_key_delivery(
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        if bodies.values().any(|body| {
            aca::secret_volume(&aca::without_seed_install_volume(body))
                || matches!(aca::reader_delivery(body), Ok(Some(_)))
        }) {
            return Err(reader_source_refused());
        }
        Self::with_base(BASE, bodies, identity, client_id, false)
    }

    /// ITEM-010: [`Self::for_key_delivery`] for one reviewed successor only
    /// ([`super::worker::successor_delivery`]): its single original writer
    /// body declares no installer, and exactly the successor's generated
    /// volumes (its data, startup token and six-file runtime Secret volume,
    /// [`successor_volumes`]). Any other body or Secret volume is refused;
    /// the general PUT path still refuses this body.
    pub(super) fn for_successor(
        successor: &Successor<'_>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::successor_at(BASE, successor, identity, client_id, false)
    }

    /// [`Self::for_successor`] at a loopback test endpoint.
    #[cfg(test)]
    pub(super) fn successor_for_test(
        base: &str,
        successor: &Successor<'_>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::successor_at(base, successor, identity, client_id, true)
    }

    fn successor_at(
        base: &str,
        successor: &Successor<'_>,
        identity: IdentitySource,
        client_id: Option<String>,
        no_proxy: bool,
    ) -> Result<Self, ApiError> {
        let (operation_id, writer, body) = (
            successor.operation_id(),
            successor.writer(),
            successor.body(),
        );
        Self::successor_of(
            base,
            operation_id,
            writer,
            body,
            identity,
            client_id,
            no_proxy,
        )
    }

    /// [`Self::successor_at`]'s gate. A reader layout is refused outright;
    /// any other volume layout ([`aca::reader_delivery`] refuses the
    /// successor's own as a malformed reader one) must equal the generated
    /// successor volumes exactly.
    fn successor_of(
        base: &str,
        operation_id: &str,
        writer: &str,
        body: &Value,
        identity: IdentitySource,
        client_id: Option<String>,
        no_proxy: bool,
    ) -> Result<Self, ApiError> {
        let volumes = successor_volumes(operation_id).ok_or_else(reader_source_refused)?;
        if aca::seed_install_operation(body).is_some()
            || matches!(aca::reader_delivery(body), Ok(Some(_)))
            || body.pointer("/properties/template/volumes") != Some(&volumes)
        {
            return Err(reader_source_refused());
        }
        let bodies = BTreeMap::from([(writer.to_owned(), body.clone())]);
        Self::with_base(base, bodies, identity, client_id, no_proxy)
    }

    /// [`Self::new`] for a reader profile whose declared secrets this adapter
    /// itself sends on the bound create, from `tokens` (the tenant's
    /// custody-backed reader token) and the staged, digest-checked resolved
    /// projections ([`Arm::stage_reader_secrets`]). A body declaring any
    /// Secret volume other than exactly the reader layout is still refused.
    /// Staging and the create stay refused unless the adapter is bound
    /// ([`Self::with_bound_creates`]); nothing else changes.
    pub(super) fn with_reader_source(
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
        tokens: ReaderTokens,
    ) -> Result<Self, ApiError> {
        Self::reader_at(BASE, bodies, identity, client_id, Some(tokens), false)
    }

    /// No bound creates, no staging, no new updates. Retained update
    /// handles can still be polled and checked against the exact profile.
    pub(super) fn reader_readback(
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::reader_at(BASE, bodies, identity, client_id, None, false)
    }

    fn reader_at(
        base: &str,
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
        tokens: Option<ReaderTokens>,
        no_proxy: bool,
    ) -> Result<Self, ApiError> {
        if bodies.values().any(|body| {
            aca::secret_volume(body) && !matches!(aca::reader_delivery(body), Ok(Some(_)))
        }) {
            return Err(reader_source_refused());
        }
        let mut client = Self::with_base(base, bodies, identity, client_id, no_proxy)?;
        client.reader_tokens = tokens;
        Ok(client)
    }

    /// The adapter for a loopback test endpoint.
    #[cfg(test)]
    fn for_test(
        base: &str,
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        Self::with_base(base, bodies, identity, client_id, true)
    }

    fn with_base(
        base: &str,
        bodies: BTreeMap<String, Value>,
        identity: IdentitySource,
        client_id: Option<String>,
        no_proxy: bool,
    ) -> Result<Self, ApiError> {
        let base = Url::parse(base)
            .ok()
            .filter(Url::has_host)
            .ok_or_else(|| invalid("the Resource Manager endpoint is invalid"))?;
        let mut keyed = BTreeMap::new();
        for (id, body) in bodies {
            if keyed.insert(id.to_ascii_lowercase(), body).is_some() {
                return Err(invalid("profile resource IDs differ only in case"));
            }
        }
        Ok(Self {
            base,
            bodies: keyed,
            stop_only: BTreeSet::new(),
            // Its token client bypasses any proxy on purpose: IMDS is link-local.
            credential: ManagementCredential::new(identity, client_id)?,
            http: azure::client(no_proxy)?,
            clock: Clock::default(),
            bound: None,
            actuator: None,
            reader_tokens: None,
            staged: Mutex::new(BTreeMap::new()),
        })
    }

    /// The operation-bound create contract: lets this adapter dispatch a
    /// new create, and only at a container app named
    /// [`aca::bound_app_name`] of `operation_id` (32 lowercase hex). ACA has
    /// no proven create-only primitive (a PUT with `If-None-Match: *`
    /// overwrote an existing app), so safety rests on three bindings instead:
    /// - the name: derived from the operation ID, which the create intent
    ///   binds to its tenant before submission, so no other operation, tenant
    ///   or deployment ever addresses it, and the driver's pre-read refuses
    ///   (never adopts) anything already there;
    /// - the actor: one claimed attempt per operation dispatches the single
    ///   PUT, never retried; every reply that is not a coded rejection leaves
    ///   a pollable readback handle (outcome unknown until reconciled);
    /// - provenance: a tagged bound app reads as ours only when ARM's
    ///   `systemData` records our own principal as its creator (see
    ///   [`creator_matches`]), so a racing creator that our PUT overwrote and
    ///   tagged is never settled, adopted or activated: it stays unknown.
    ///
    /// Updates, deletes and stops stay refused. The residual window (a
    /// foreign app created at this name between the pre-read and the PUT) is
    /// detected, not prevented: the PUT overwrites it. Provenance names only
    /// the identity, so an app our identity created in another dispatch
    /// (a late PUT of an earlier attempt) also reads as ours. Neither alone
    /// is a create-only or ownership fence. Production binds an adapter only
    /// with a live RBAC isolation proof ([`super::aca::isolation`]) and its
    /// actuator ([`Self::with_actuator`]): then no other supported principal
    /// can write in the group or act as the identity, the journal admits
    /// one create request per name per never-reused operation, and so the
    /// residual writers are the declared trusted administrators only
    /// ([`super::worker::production_arm`]).
    pub(super) fn with_bound_creates(mut self, operation_id: &str) -> Result<Self, ApiError> {
        if !is_hex(operation_id, 32) {
            return Err(invalid("a bound create needs a 32-hex operation ID"));
        }
        self.bound = Some(operation_id.into());
        Ok(self)
    }

    /// Requires every create's token to carry the object ID (`oid` claim)
    /// `object_id`, the isolation proof's actuator; any other token is
    /// refused before the PUT, so a misconfigured client ID can never create
    /// outside the proven boundary.
    pub(super) fn with_actuator(mut self, object_id: &str) -> Self {
        self.actuator = Some(object_id.into());
        self
    }

    /// Read-only: one GET of an Azure RBAC path
    /// (`…/providers/Microsoft.Authorization/…`) at `api`, its body bytes on
    /// 200, else why it is unknown. Sends nothing but that GET (and the token
    /// request); refuses any path that is not a plain absolute path.
    pub(super) fn authorization_read(&self, path: &str, api: &str) -> Result<Vec<u8>, String> {
        let plain = path.starts_with('/')
            && path.contains("/providers/Microsoft.Authorization/")
            && !path.contains(['?', '#', '%', '\\'])
            && !path
                .split('/')
                .any(|segment| segment == "." || segment == "..")
            && api.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !plain {
            return Err("path_invalid".into());
        }
        let token = self.token().ok_or("token_unavailable")?;
        let reply = self
            .fetch(&self.url_version(path, "", api), &token, None)
            .ok_or("unavailable")?;
        match (reply.status, reply.body) {
            (200, Some(body)) => Ok(body),
            (200, None) => Err("unreadable".into()),
            (status, _) => Err(format!("http_{status}")),
        }
    }

    /// Whether `id` is a container app at a name bound to this adapter's
    /// operation.
    fn bound_app(&self, id: &str) -> bool {
        self.bound.as_deref().is_some_and(|operation| {
            resource_id::parse(id).is_some_and(|(kind, name)| {
                kind == Type::ContainerApp && aca::is_bound_app_name(operation, name)
            })
        })
    }

    /// ITEM-013 prerequisite (offline): also lets this adapter stop each of
    /// `ids`, and only stop them, with no profile body. A Stop sends no body,
    /// so it needs none. A new stop is still refused (`stop_fence_unproven`,
    /// see [`Self::admit`]); a stop handle persisted earlier still polls,
    /// proven only by our owner tag and a complete inactive revision
    /// inventory. Each ID must be a
    /// well-formed, non-singleton container app ID that is not also mapped,
    /// and appear once (IDs compare ASCII case-insensitively). This proves
    /// nothing about ACA stop semantics, and no production caller passes
    /// any ID yet.
    pub(super) fn with_stop_only(
        mut self,
        ids: impl IntoIterator<Item = String>,
    ) -> Result<Self, ApiError> {
        for id in ids {
            let app = resource_id::parse(&id).is_some_and(|(kind, name)| {
                kind == Type::ContainerApp && !resource_id::singleton(name)
            });
            if !app {
                return Err(invalid(
                    "a stop-only ID must be a non-singleton container app",
                ));
            }
            let key = id.to_ascii_lowercase();
            if self.bodies.contains_key(&key) || !self.stop_only.insert(key) {
                return Err(invalid("a stop-only ID is mapped or listed twice"));
            }
        }
        Ok(self)
    }

    /// Whether `url` is under the base: same scheme, host and port, no
    /// credentials, and a path inside the base path.
    fn under(&self, url: &Url) -> bool {
        let base = self.base.path().trim_end_matches('/');
        url.scheme() == self.base.scheme()
            && url.host_str() == self.base.host_str()
            && url.port_or_known_default() == self.base.port_or_known_default()
            && url.username().is_empty()
            && url.password().is_none()
            && url
                .path()
                .strip_prefix(base)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// `{base}{id}{suffix}?api-version=…`; `id` is a parsed resource ID and
    /// `suffix` checked path text, so neither escapes the path.
    fn url(&self, id: &str, suffix: &str) -> Url {
        self.url_version(id, suffix, API_VERSION)
    }

    fn url_version(&self, id: &str, suffix: &str, api: &str) -> Url {
        let mut url = self.base.clone();
        url.set_path(&format!(
            "{}{id}{suffix}",
            self.base.path().trim_end_matches('/')
        ));
        url.set_query(Some(&format!("api-version={api}")));
        url
    }

    /// Only read an origin against the same approved profile as the probe.
    pub(super) fn probe_origin(&self, app: &str, owner: &str, digest: &str) -> Option<String> {
        if digest::config_digest(self.body(app)?) != digest {
            return None;
        }
        self.reader_origin(app, owner)
    }

    /// The profile body of `id`, matched ASCII case-insensitively.
    fn body(&self, id: &str) -> Option<&Value> {
        self.bodies.get(&id.to_ascii_lowercase())
    }

    /// `Bearer <token>` for the management audience, if one is available.
    fn token(&self) -> Option<String> {
        self.credential.authorization().ok()
    }

    /// One GET with the token, only ever to a URL under the base; no
    /// redirect is followed and nothing is retried. `None` when no response
    /// arrived. The adapter sends nothing else: every new mutation is
    /// refused ([`Self::admit`]).
    fn fetch(&self, url: &Url, token: &str, observation: Option<&Observation>) -> Option<Reply> {
        if !self.under(url) {
            return None;
        }
        let mut request = self.http.get(url.clone()).header("authorization", token);
        if let Some(observation) = observation {
            // Per-request timeout overrides the client's 120-second limit;
            // shorten that limit for expiry, never lengthen it.
            request = request.timeout(observation.remaining().ok()?.min(Duration::from_secs(120)));
        }
        let response = request.send().ok()?;
        let reply = Reply {
            status: response.status().as_u16(),
            body: azure::read_limited(response, BODY_MAX).ok(),
        };
        if let Some(observation) = observation {
            observation.remaining().ok()?;
        }
        Some(reply)
    }

    /// The resource `id` as a JSON object, `None` when ARM says it does not
    /// exist; `Err` names why neither is known.
    fn get(&self, id: &str, token: &str) -> Result<Option<Value>, String> {
        self.get_during(id, token, None)
    }

    fn get_during(
        &self,
        id: &str,
        token: &str,
        observation: Option<&Observation>,
    ) -> Result<Option<Value>, String> {
        let api = observation.map_or(API_VERSION, |context| context.envelope.api.as_str());
        let reply = self
            .fetch(&self.url_version(id, "", api), token, observation)
            .ok_or("unavailable")?;
        match reply.status {
            404 => Ok(None),
            200 => {
                let found = reply.json().ok_or("unparseable")?;
                if !found
                    .get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|returned| returned.eq_ignore_ascii_case(id))
                {
                    return Err("resource_mismatch".into());
                }
                Ok(Some(found))
            }
            status => Err(format!("http_{status}")),
        }
    }

    /// One bounded GET of the retained workload identity. This is evidence
    /// of the mapping only, not of effective permissions or a fence.
    fn associated(
        &self,
        identity: &super::reader_inputs::Identity,
        declared: &Value,
    ) -> Result<ManagementSubject, ApiError> {
        let token = self.token().ok_or_else(|| {
            super::conflict("token_unavailable", "no management token; nothing was sent")
        })?;
        if let Some(actuator) = &self.actuator
            && !claims(&token)
                .and_then(|c| c.get("oid").and_then(Value::as_str).map(str::to_owned))
                .is_some_and(|oid| oid.eq_ignore_ascii_case(actuator))
        {
            return Err(super::conflict(
                "actuator_identity_mismatch",
                "the management token does not carry the proven isolation actuator; nothing was sent",
            ));
        }
        let subject = ManagementSubject::of(&token).ok_or_else(association_unproven)?;
        if !declares_only(declared, identity) {
            return Err(association_unproven());
        }
        let url = self.url_version(&identity.resource_id, "", IDENTITY_API_VERSION);
        let found = self
            .fetch(&url, &token, None)
            .filter(|reply| reply.status == 200)
            .and_then(|reply| reply.json())
            .ok_or_else(association_unproven)?;
        let mapping =
            ManagementSubject::mapped(&found, identity).ok_or_else(association_unproven)?;
        if mapping.object == subject.object || mapping.directory != subject.directory {
            return Err(association_unproven());
        }
        Ok(subject)
    }

    /// Read-only: one GET of the container app `id`, `None` when it does not
    /// exist, else why it is unknown. It sends nothing but that GET (and the
    /// token request).
    pub(super) fn app_readback(&self, id: &str) -> Result<Option<Value>, String> {
        if resource_id::parse(id).map(|(kind, _)| kind) != Some(Type::ContainerApp) {
            return Err("app_invalid".into());
        }
        let token = self.token().ok_or("token_unavailable")?;
        self.get(id, &token)
    }

    /// Read-only: one GET of a managed environment's usage list
    /// (`{environment}/usages`), as a JSON object, else why it is unknown.
    /// It sends nothing but that GET (and the token request).
    pub(super) fn environment_usages(&self, environment: &str) -> Result<Value, String> {
        if resource_id::parse(environment).map(|(kind, _)| kind) != Some(Type::ManagedEnvironment) {
            return Err("environment_invalid".into());
        }
        let token = self.token().ok_or("token_unavailable")?;
        let reply = self
            .fetch(&self.url(environment, "/usages"), &token, None)
            .ok_or("unavailable")?;
        match reply.status {
            200 => reply.json().ok_or_else(|| "unparseable".into()),
            status => Err(format!("http_{status}")),
        }
    }

    /// The tagged body of an admitted new call, else why it is refused,
    /// before any token or request. Only a create at a bound name of a bound
    /// adapter is admitted ([`Self::with_bound_creates`]). The local
    /// checks come first, with their own codes: a valid, mapped (or, for a
    /// Stop only, stop-only), non-singleton container app and, for a write,
    /// the profile body the driver's digest names, with our owner tag. Every
    /// call that passes them is then refused, as no server-enforced
    /// primitive is proven for it: no create-only primitive, no conditional
    /// update (If-Match/ETag), and nothing binding the owner-check GET to a
    /// DELETE or to the revision deactivations (the ACA REST references
    /// document no conditional header for either; that proves nothing
    /// either way). Between such a GET and the mutation a replacement could
    /// be overwritten, deleted or stopped, and readback could not tell.
    ///
    /// Return the management subject checked before opening reader credentials.
    fn admit(&self, call: &Call) -> Result<(Vec<u8>, Option<ManagementSubject>), ArmError> {
        let (kind, name) = match resource_id::parse(&call.resource) {
            Some(parsed) => parsed,
            None => return Err(refused("resource_id_invalid")),
        };
        if resource_id::singleton(name) {
            return Err(refused("singleton_refused"));
        }
        if kind != Type::ContainerApp {
            return Err(refused("resource_type_unsupported"));
        }
        let Some(body) = self.body(&call.resource) else {
            return Err(match call.verb {
                Verb::Stop if self.stop_only.contains(&call.resource.to_ascii_lowercase()) => {
                    refused("stop_fence_unproven")
                }
                _ => refused("resource_unmapped"),
            });
        };
        let sendable = |config_digest: &str| {
            if digest::config_digest(body) == config_digest {
                tagged(body, &call.owner)
            } else {
                Err(refused("config_digest_mismatch"))
            }
        };
        match &call.verb {
            Verb::Put { config_digest } => {
                let sent = sendable(config_digest)?;
                if !self.bound_app(&call.resource) {
                    return Err(if self.bound.is_some() {
                        refused("create_name_unbound")
                    } else {
                        refused("create_primitive_unproven")
                    });
                }
                if !aca::secret_volume(body) && !matches!(aca::reader_delivery(body), Ok(Some(_))) {
                    return Ok((sent, None));
                }
                // A declared secret is sent only from the staged, checked set.
                let staged = self.staged.lock().map_err(|_| ArmError::Unknown)?;
                let Some(secrets) = staged.get(&call.resource.to_ascii_lowercase()) else {
                    return Err(refused("reader_secret_source_unproven"));
                };
                if secrets.owner != call.owner {
                    return Err(refused("reader_secret_source_unproven"));
                }
                Ok((
                    with_secrets(sent, &secrets.values)?,
                    secrets.subject.clone(),
                ))
            }
            Verb::Update { config_digest } => {
                sendable(config_digest)?;
                Err(refused("update_fence_unproven"))
            }
            Verb::Delete => Err(refused("delete_fence_unproven")),
            Verb::Stop => Err(refused("stop_fence_unproven")),
        }
    }

    /// The one PUT of an admitted bound create (see
    /// [`Self::with_bound_creates`]), never retried. Refused, with nothing
    /// sent, without a clock or a token; refused after sending only for a
    /// coded ARM rejection. Any other outcome (no response, a 5xx, an
    /// uncoded reply) is unknown: the handle reads the resource back, and
    /// only an exact readback with our provenance settles it.
    ///
    /// Encrypted reader staging and dispatch must use the same subject.
    fn create(
        &self,
        call: &Call,
        body: Vec<u8>,
        subject: Option<&ManagementSubject>,
        check: &dyn Fn() -> Result<(), ArmError>,
    ) -> Result<String, ArmError> {
        let started = self
            .clock
            .now()
            .ok_or_else(|| refused("clock_unavailable"))?;
        let deadline = started
            .checked_add(POLL_BUDGET_MS)
            .ok_or_else(|| refused("handle_invalid"))?;
        let seal = |handle: &Handle| {
            let envelope = Envelope {
                api: API_VERSION.into(),
                deadline,
                op: handle.persisted(),
                owner: call.owner.clone(),
                started,
            };
            envelope.valid().then_some(())?;
            envelope.persisted()
        };
        let readback = Handle::Resource(&call.resource, Type::ContainerApp);
        let base = seal(&readback).ok_or_else(|| refused("handle_invalid"))?;
        let token = self.token().ok_or_else(|| refused("token_unavailable"))?;
        if let Some(actuator) = &self.actuator {
            let oid = claims(&token)
                .and_then(|c| c.get("oid").and_then(Value::as_str).map(str::to_owned));
            if !oid.is_some_and(|oid| oid.eq_ignore_ascii_case(actuator)) {
                return Err(refused("actuator_identity_mismatch"));
            }
        }
        if subject.is_some() && ManagementSubject::of(&token).as_ref() != subject {
            return Err(refused(ASSOCIATION_UNPROVEN));
        }
        let request = self
            .http
            .put(self.url(&call.resource, ""))
            .header("authorization", &token)
            .header("content-type", "application/json")
            .body(body);
        check()?;
        // A token refresh or the final check (which may reread the writer
        // authority) can leave even the first readback out of time. Only
        // refuse before dispatch; expiry after sending cannot undo a PUT.
        let now = self
            .clock
            .now()
            .ok_or_else(|| refused("clock_unavailable"))?;
        if now >= deadline {
            return Err(refused("observation_expired"));
        }
        let sent = request.send();
        let Ok(response) = sent else {
            return Ok(base);
        };
        let status = response.status().as_u16();
        let monitor = response
            .headers()
            .get("azure-asyncoperation")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| Url::parse(value).ok())
            .filter(|url| self.under(url));
        let reply = Reply {
            status,
            body: azure::read_limited(response, BODY_MAX).ok(),
        };
        match (status, reply.code()) {
            (200..=202, _) => Ok(monitor
                .and_then(|url| seal(&Handle::Async(url, Box::new(readback))))
                .unwrap_or(base)),
            (400 | 401 | 403 | 404 | 409 | 422 | 429, Some(code)) => Err(ArmError::Refused(code)),
            _ => Ok(base),
        }
    }

    /// Every revision of the app `app` (at `id`) with its `active` flag as
    /// listed, or `None` unless every page was read and every entry is a
    /// well-formed revision of this app (see [`revision`]). Next pages are
    /// followed only along this app's own list ([`Self::continuation`]),
    /// for at most [`MAX_PAGES`] pages.
    fn inventory_during(
        &self,
        id: &str,
        token: &str,
        app: &Value,
        writer: Option<WriterLaunch<'_>>,
        observation: Option<&Observation>,
    ) -> Option<Vec<Listed>> {
        let (_, own) = resource_id::parse(id)?;
        // App names never contain `--`, so no other app's revision has this prefix.
        let prefix = format!("{own}--");
        let body = match writer {
            Some(WriterLaunch::Installer(p)) => Some(p.body()),
            Some(WriterLaunch::Successor(desired)) => Some(desired),
            None => self.body(id),
        };
        let mut shadow = app.clone();
        let mut revisions: Vec<Listed> = Vec::new();
        let api = observation.map_or(API_VERSION, |context| context.envelope.api.as_str());
        let mut next = Some(self.url_version(id, "/revisions", api));
        for _ in 0..MAX_PAGES {
            let Some(url) = next.take() else {
                break;
            };
            let reply = self.fetch(&url, token, observation)?;
            if reply.status != 200 {
                return None;
            }
            let page = reply.json()?;
            for item in page.get("value")?.as_array()? {
                let (listed, flagged) = revision(item, id, &prefix, &mut shadow, body)?;
                if listed.active {
                    match writer {
                        Some(WriterLaunch::Installer(p)) if !p.observed(&shadow) => return None,
                        Some(WriterLaunch::Successor(desired)) => {
                            // The shadow inherits the app's workload profile, not
                            // the one reported on the revision itself.
                            if !flagged
                                || item.pointer("/properties/replicas")?.as_f64()? != 1.0
                                || !aca::replica_storage_matches(desired, item)
                            {
                                return None;
                            }
                            super::seed::custody::delivery::successor_bound(
                                self.bound.as_deref()?,
                                id,
                                desired,
                                &shadow,
                            )?;
                        }
                        _ => {}
                    }
                }
                let name = &listed.name;
                if revisions
                    .iter()
                    .any(|(seen, ..)| seen.name.eq_ignore_ascii_case(name))
                {
                    return None;
                }
                revisions.push((listed, flagged, aca::storage_drift(body, item)));
            }
            next = match page.get("nextLink") {
                None | Some(Value::Null) => None,
                Some(Value::String(link)) if link.is_empty() => None,
                Some(Value::String(link)) => Some(self.continuation(id, link, api)?),
                Some(_) => return None,
            };
        }
        next.is_none().then_some(revisions)
    }

    /// A next-page `link` of the revision list of `id`, `None` unless it is
    /// under the base, on exactly that list's path (ARM IDs compare ASCII
    /// case-insensitively) and asks the current request's API version once,
    /// with no `$filter` (we never send one, and it would hide revisions).
    /// If ARM omits `api-version`, pin the current version before requesting
    /// the link. Any other query, such as a skip token, is the provider's own.
    fn continuation(&self, id: &str, link: &str, api: &str) -> Option<Url> {
        let mut url = Url::parse(link).ok()?;
        let versions: Vec<_> = url
            .query_pairs()
            .filter(|(key, _)| key.eq_ignore_ascii_case("api-version"))
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        match versions.as_slice() {
            [] => {
                url.query_pairs_mut().append_pair("api-version", api);
            }
            [(_, version)] if version == api => {}
            _ => return None,
        }
        let pairs = || url.query_pairs();
        let bound = self.under(&url)
            && url
                .path()
                .eq_ignore_ascii_case(self.url(id, "/revisions").path())
            && pairs()
                .filter(|(key, _)| key.eq_ignore_ascii_case("api-version"))
                .count()
                == 1
            && !pairs().any(|(key, _)| key.eq_ignore_ascii_case("$filter"));
        bound.then_some(url)
    }

    /// A persisted handle parsed back: a monitor URL under the base with a
    /// fallback (see [`fallback`]), a fallback alone, or a stop handle.
    fn handle<'a>(&self, operation: &'a str) -> Option<Handle<'a>> {
        let monitor = |rest: &'a str| {
            let (url, rest) = rest.split_once(' ')?;
            let url = Url::parse(url).ok().filter(|url| self.under(url))?;
            Some((url, Box::new(fallback(rest)?)))
        };
        if let Some(rest) = operation.strip_prefix(ASYNC) {
            monitor(rest).map(|(url, fallback)| Handle::Async(url, fallback))
        } else if let Some(rest) = operation.strip_prefix(LOCATION) {
            monitor(rest).map(|(url, fallback)| Handle::Location(url, fallback))
        } else if let Some(id) = operation.strip_prefix(STOP) {
            app(id).map(Handle::Stop)
        } else if let Some(rest) = operation.strip_prefix(STOP_FAILED) {
            let (id, code) = rest.split_once(AT)?;
            let code = Some(code).filter(|code| sanitize(code).as_deref() == Some(*code))?;
            app(id).map(|id| Handle::StopFailed(id, code))
        } else {
            fallback(operation)
        }
    }

    fn decode(&self, operation: &str) -> Option<Stored> {
        if !text(operation) {
            return None;
        }
        if operation.starts_with("arm:") {
            let json = operation.strip_prefix("arm:1:")?;
            let envelope: Envelope = serde_json::from_str(json).ok()?;
            if !envelope.valid() {
                return None;
            }
            self.handle(&envelope.op)?;
            Some(Stored::V1(envelope))
        } else {
            self.handle(operation)?;
            Some(Stored::Legacy {
                api: LEGACY_API_VERSION,
                op: operation.into(),
            })
        }
    }

    /// Polls `handle`. A monitor that no longer answers definitively (a
    /// Location reply other than 2xx or a coded 400/409/422, an
    /// Azure-AsyncOperation reply other than 200) is replaced by its
    /// fallback, a conservative readback of the resource.
    fn watch(
        &self,
        handle: &Handle,
        token: &str,
        observation: &Observation,
    ) -> Result<Poll, ArmError> {
        observation.remaining()?;
        let fetch = |url: &Url| self.fetch(url, token, Some(observation));
        let get = |id: &str| self.get_during(id, token, Some(observation));
        let completed = |poll, fallback: &Handle| match poll {
            Poll::Succeeded if matches!(fallback, Handle::Absent(_)) => {
                self.watch(fallback, token, observation)
            }
            poll => Ok(poll),
        };
        let check_owner = |found: &Value| {
            let expected = &observation.envelope.owner;
            match owner_tag(found)? {
                Some(actual) if &actual == expected => Ok(()),
                _ => Err(ArmError::Unknown),
            }
        };
        match handle {
            Handle::Location(url, fallback) => {
                let reply = fetch(url).ok_or(ArmError::Unknown)?;
                match (reply.status, reply.code()) {
                    (202, _) => Ok(Poll::Running),
                    (200 | 201 | 204, _) => completed(Poll::Succeeded, fallback),
                    (400 | 409 | 422, Some(code)) => Ok(Poll::Failed(code)),
                    _ => self.watch(fallback, token, observation),
                }
            }
            Handle::Async(url, fallback) => {
                let reply = fetch(url).ok_or(ArmError::Unknown)?;
                if reply.status != 200 {
                    return self.watch(fallback, token, observation);
                }
                let operation = reply.json().ok_or(ArmError::Unknown)?;
                let status = operation
                    .get("status")
                    .and_then(Value::as_str)
                    .ok_or(ArmError::Unknown)?;
                completed(terminal(status, reply.code()), fallback)
            }
            Handle::Resource(id, kind) => match get(id) {
                Ok(Some(_)) if *kind == Type::Storage => Ok(Poll::Succeeded),
                Ok(Some(found)) => Ok(terminal(state(&found), None)),
                Ok(None) | Err(_) => Err(ArmError::Unknown),
            },
            Handle::Update(id, sent) => {
                // The profile body is only the shape the observed body is
                // projected onto; the comparison is with the digest sent.
                let body = self.body(id).ok_or(ArmError::Unknown)?;
                match get(id) {
                    // Any terminal state of another configuration is stale.
                    Ok(Some(found)) => Ok(match terminal(state(&found), None) {
                        poll if digest::observed_digest(body, &found) == *sent => poll,
                        _ => Poll::Running,
                    }),
                    Ok(None) | Err(_) => Err(ArmError::Unknown),
                }
            }
            Handle::Absent(id) => match get(id) {
                Ok(None) => Ok(Poll::Succeeded),
                Ok(Some(found)) => {
                    check_owner(&found)?;
                    Ok(Poll::Running)
                }
                Err(_) => Err(ArmError::Unknown),
            },
            Handle::Stop(id) => match get(id) {
                Ok(None) => Ok(Poll::Succeeded),
                Ok(Some(found)) => {
                    check_owner(&found)?;
                    let revisions = self
                        .inventory_during(id, token, &found, None, Some(observation))
                        .ok_or(ArmError::Unknown)?;
                    Ok(if revisions.iter().any(|(revision, ..)| revision.active) {
                        Poll::Running
                    } else {
                        Poll::Succeeded
                    })
                }
                Err(_) => Err(ArmError::Unknown),
            },
            Handle::StopFailed(_, code) => Ok(Poll::Failed((*code).into())),
        }
    }
}

impl Arm for ArmClient {
    /// Only for an adapter bound to an operation
    /// ([`Self::with_bound_creates`]), and then only at that operation's
    /// bound names. No server-enforced create-only primitive is proven for
    /// ACA (`arm19a`); otherwise [`Self::admit`] refuses any new create.
    fn dispatches_new_creates(&self) -> bool {
        self.bound.is_some()
    }

    /// Never: no server-enforced conditional update (If-Match/ETag) is
    /// proven for ACA, and [`Self::admit`] refuses any new update regardless.
    /// Update handles persisted earlier still poll.
    fn dispatches_new_updates(&self) -> bool {
        false
    }

    /// Never: no server-enforced ownership fence binding the owner-check
    /// GET to the DELETE is proven for ACA, and [`Self::admit`] refuses any
    /// new delete regardless. Delete handles persisted earlier still poll.
    fn dispatches_new_deletes(&self) -> bool {
        false
    }

    /// Never: no server-enforced ownership fence binding the owner-check
    /// GET to the revision deactivations is proven for ACA, and
    /// [`Self::admit`] refuses any new stop regardless. Stop handles
    /// persisted earlier still poll.
    fn dispatches_new_stops(&self) -> bool {
        false
    }

    /// Stages `secrets` plus the tenant's reader token as `token_ref` for
    /// the bound reader app `app`'s create. Refused
    /// (`reader_secret_source_unproven`), with nothing staged or sent,
    /// unless this adapter has a reader token source and is bound, `app` is
    /// a mapped bound app declaring the reader layout, `token_ref` is one of
    /// its env secret references (not a projection) or, for the current
    /// layout, exactly its startup token volume's secret, the staged names are
    /// exactly the body's declared ones ([`aca::reader_secret_names`]), and
    /// every file's bytes are UTF-8 matching its digest. No error repeats a
    /// value.
    ///
    /// For a new encrypted reader, verify the declared identity on Azure
    /// before asking custody for the original key or startup token.
    fn stage_reader_secrets<'a>(
        &self,
        app: &str,
        tenant: &str,
        token_ref: &str,
        secrets: &[super::reader_inputs::SecretFile],
        identity: &super::reader_inputs::Identity,
        recheck: &dyn Fn() -> Result<
            Option<super::reader_inputs::CredentialEnrollment<'a>>,
            ApiError,
        >,
    ) -> Result<(), ApiError> {
        self.staged
            .lock()
            .map_err(|_| reader_source_refused())?
            .remove(&app.to_ascii_lowercase());
        let tokens = self
            .reader_tokens
            .as_ref()
            .ok_or_else(reader_source_refused)?;
        let body = self
            .body(app)
            .filter(|_| self.bound_app(app))
            .ok_or_else(reader_source_refused)?;
        if !declares_only(body, identity) {
            return Err(reader_source_refused());
        }
        let delivery = match aca::reader_delivery(body) {
            Ok(Some(delivery)) => delivery,
            _ => return Err(reader_source_refused()),
        };
        let want = aca::reader_secret_names(body).ok_or_else(reader_source_refused)?;
        let operation = self.bound.as_deref().ok_or_else(reader_source_refused)?;
        let key_ref = super::reader_inputs::staged_key(body, operation, tenant, app)
            .map_err(|_| reader_source_refused())?;
        if delivery
            .projections
            .iter()
            .any(|(name, _)| name == token_ref)
            || !want.contains(token_ref)
            || delivery
                .token
                .as_deref()
                .is_some_and(|token| token != token_ref)
        {
            return Err(reader_source_refused());
        }
        let mut names: BTreeSet<String> = BTreeSet::from([token_ref.to_owned()]);
        if let Some(reference) = &key_ref
            && (delivery.token.is_none() || !names.insert(reference.clone()))
        {
            return Err(reader_source_refused());
        }
        let mut staged = Staged {
            owner: format!("{}:{tenant}", aca::OWNER_TAG),
            values: Vec::with_capacity(want.len()),
            subject: None,
        };
        for file in secrets {
            if !names.insert(file.name.clone()) || super::sha256_hex(&file.bytes) != file.sha256 {
                return Err(reader_source_refused());
            }
            let value = String::from_utf8(file.bytes.clone()).map_err(|e| {
                crate::crypto::wipe(&mut e.into_bytes());
                reader_source_refused()
            })?;
            staged.values.push((file.name.clone(), value));
        }
        if names != want {
            return Err(reader_source_refused());
        }
        let enrollment = if key_ref.is_some() {
            staged.subject = Some(self.associated(identity, body)?);
            recheck()?
        } else {
            None
        };
        let credentials = tokens(ReaderRequest {
            operation,
            tenant,
            app,
            body,
            files: secrets,
            key_ref: key_ref.as_deref(),
            enrollment,
        })?;
        staged
            .values
            .push((token_ref.to_owned(), credentials.token.expose().to_owned()));
        match (key_ref, credentials.database) {
            (Some(name), Some(original)) => {
                staged.values.push((name, original.reader_projection()))
            }
            (None, None) => {}
            _ => return Err(reader_source_refused()),
        }
        self.staged
            .lock()
            .map_err(|_| reader_source_refused())?
            .insert(app.to_ascii_lowercase(), staged);
        Ok(())
    }

    /// Refuses every new call before any token or request (see
    /// [`Self::admit`]) except an admitted bound create, sent once
    /// ([`Self::create`]); handles persisted earlier still poll.
    fn begin(&self, call: &Call) -> Result<String, ArmError> {
        self.begin_checked(call, &|| Ok(()))
    }

    fn begin_checked(
        &self,
        call: &Call,
        check: &dyn Fn() -> Result<(), ArmError>,
    ) -> Result<String, ArmError> {
        check()?;
        let (body, subject) = self.admit(call)?;
        self.create(call, body, subject.as_ref(), check)
    }

    fn poll(&self, operation: &str) -> Result<Poll, ArmError> {
        // A handle that is not ours never gets the token.
        let stored = self.decode(operation).ok_or(ArmError::Unknown)?;
        let envelope = match &stored {
            Stored::V1(envelope) => envelope,
            // A legacy string still decodes, but contains no honest original
            // observation budget. Never fabricate one or redispatch its action.
            Stored::Legacy { api, op } => {
                debug_assert_eq!(*api, LEGACY_API_VERSION);
                debug_assert!(self.handle(op).is_some());
                return Err(ArmError::Unknown);
            }
        };
        let observation = Observation {
            envelope,
            clock: &self.clock,
        };
        observation.remaining()?;
        let handle = self.handle(&envelope.op).ok_or(ArmError::Unknown)?;
        let mut fallback = &handle;
        while let Handle::Async(_, inner) | Handle::Location(_, inner) = fallback {
            fallback = inner;
        }
        if let Handle::Update(id, sent) = fallback
            && self.body(id).map(digest::config_digest).as_deref() != Some(*sent)
        {
            return Err(ArmError::Unknown);
        }
        if let Handle::StopFailed(_, code) = handle {
            observation.remaining()?;
            return Ok(Poll::Failed(code.into()));
        }
        let token = self.token().ok_or(ArmError::Unknown)?;
        observation.remaining()?;
        let result = self.watch(&handle, &token, &observation);
        observation.remaining()?;
        result
    }

    fn reader_origin(&self, id: &str, owner: &str) -> Option<String> {
        let desired = self.body(app(id)?)?;
        let env = Self::app_environment(desired)?;
        let (_, host) = self.internal_app(id, owner, desired, env, self.body(env)?)?;
        Some(format!("https://{host}"))
    }

    fn read(&self, resource: &str) -> Result<Option<Observed>, ArmError> {
        self.read_against(resource, None)
    }
}

impl ArmClient {
    /// Generated writers retain an environment ID and location, not a domain.
    /// Only the exact environment's current ARM response can supply the latter.
    pub(super) fn installed_writer(&self, id: &str, owner: &str, desired: &Value) -> Option<Value> {
        app(id)?;
        let location = desired.get("location")?.as_str()?;
        let expected = serde_json::json!({"location": location});
        let (found, _) = self.internal_app(
            id,
            owner,
            desired,
            Self::app_environment(desired)?,
            &expected,
        )?;
        // Only the legacy installer uses init and a seed bundle. For a
        // generated Secret-volume writer without it, verify the reviewed
        // successor launch, not the reader's projection layout.
        if aca::secret_volume(desired) && aca::seed_install_operation(desired).is_none() {
            super::seed::custody::delivery::successor_bound(
                self.bound.as_deref()?,
                id,
                desired,
                &found,
            )?;
        }
        Some(found)
    }

    /// Inventory the same app just verified by `installed_writer`. The
    /// reviewed launch is a comparison input, not a dispatchable ARM body.
    pub(super) fn successor_inventory(
        &self,
        id: &str,
        desired: &Value,
        found: &Value,
    ) -> Option<Observed> {
        let listed = self.inventory_during(
            id,
            &self.token()?,
            found,
            Some(WriterLaunch::Successor(desired)),
            None,
        )?;
        let mut active = listed.iter().filter(|(revision, ..)| revision.active);
        let (only, _, mounted) = active.next()?;
        let config_digest = digest::config_digest(desired);
        if active.next().is_some()
            || *mounted
            || only.config_digest != config_digest
            || found
                .pointer("/properties/latestReadyRevisionName")?
                .as_str()?
                != only.name
        {
            return None;
        }
        Some(Observed {
            owner: owner_tag(found).ok()?,
            config_digest,
            succeeded: state(found).eq_ignore_ascii_case("Succeeded"),
            revisions: Revisions::Complete(
                listed.into_iter().map(|(revision, ..)| revision).collect(),
            ),
            mounts: false,
        })
    }

    /// Revision counts can lead startup or lag replacement. A Pending writer
    /// must also have a single running container in the verified inventory.
    pub(super) fn successor_replica(
        &self,
        id: &str,
        desired: &Value,
        inventory: &Observed,
    ) -> Option<RunningReplica> {
        let Revisions::Complete(revisions) = &inventory.revisions else {
            return None;
        };
        let token = self.token()?;
        let mut writer = None;
        for revision in revisions {
            let path = format!("{id}/revisions/{}/replicas", revision.name);
            let reply = self.fetch(&self.url(&path, ""), &token, None)?;
            if reply.status != 200 {
                return None;
            }
            let page = reply.json()?;
            if !matches!(
                aca::at(&page, &["nextLink"]).ok()?,
                None | Some(Value::Null)
            ) {
                return None;
            }
            match (
                revision.active,
                aca::at(&page, &["value"]).ok()??.as_array()?.as_slice(),
            ) {
                (false, []) => {}
                (true, [item]) if writer.is_none() => {
                    writer = Some(RunningReplica::read(item, &path, desired)?);
                }
                _ => return None,
            }
        }
        writer
    }

    fn app_environment(desired: &Value) -> Option<&str> {
        let properties = desired.get("properties")?;
        let env = properties
            .get("managedEnvironmentId")
            .or_else(|| properties.get("environmentId"))?
            .as_str()?;
        (resource_id::parse(env)?.0 == Type::ManagedEnvironment).then_some(env)
    }

    fn internal_app(
        &self,
        id: &str,
        owner: &str,
        desired: &Value,
        env: &str,
        expected: &Value,
    ) -> Option<(Value, String)> {
        let token = self.token()?;
        let environment = self.get(env, &token).ok()??;
        let found = self.get(id, &token).ok()??;
        for (want, live) in [(expected, &environment), (desired, &found)] {
            if !aca::at(live, &["properties", "provisioningState"])
                .ok()??
                .as_str()?
                .eq_ignore_ascii_case("Succeeded")
                || digest::observed_digest(want, live) != digest::config_digest(want)
                || aca::at(live, &["id"]).is_err()
                || aca::at(live, &["location"]).is_err()
                || aca::at(live, &["tags"]).is_err()
                || aca::storage_drift(Some(want), live)
            {
                return None;
            }
        }
        if owner_tag(&environment)
            .ok()?
            .is_some_and(|tag| tag.starts_with(OWNER_TAG) && tag != owner)
            || aca::at(&found, &["systemData", "createdBy"]).is_err()
            || aca::at(&found, &["systemData", "createdByType"]).is_err()
            || owner_tag(&found).ok()?? != owner
            || !creator_matches(&found, &token)
            || aca::identity_drift(Some(desired), &found)
            || aca::secret_drift(Some(desired), &found)
        {
            return None;
        }
        // ACA can echo both environment ID fields. Neither may disagree.
        for key in ["environmentId", "managedEnvironmentId"] {
            if let Some(value) = aca::at(&found, &["properties", key]).ok()?
                && !value.as_str()?.eq_ignore_ascii_case(env)
            {
                return None;
            }
        }
        let domain = aca::at(&environment, &["properties", "defaultDomain"])
            .ok()??
            .as_str()?;
        let ingress = aca::at(&found, &["properties", "configuration", "ingress"]).ok()??;
        // The desired shape omits ACA's HTTP default and optional TCP ports.
        let transport = match aca::at(ingress, &["transport"]).ok()? {
            None => "auto",
            Some(value) => value.as_str()?,
        };
        if aca::at(ingress, &["external"]).ok()??.as_bool()?
            || aca::at(ingress, &["allowInsecure"]).ok()??.as_bool()?
            || aca::at(ingress, &["targetPort"]).is_err()
            || !["auto", "http", "http2"]
                .iter()
                .any(|mode| transport.eq_ignore_ascii_case(mode))
            || aca::at(ingress, &["exposedPort"])
                .ok()?
                .is_some_and(|port| !port.is_null() && port.as_u64() != Some(0))
            || aca::at(ingress, &["additionalPortMappings"])
                .ok()?
                .is_some_and(|ports| {
                    !ports.is_null() && !ports.as_array().is_some_and(Vec::is_empty)
                })
        {
            return None;
        }
        let fqdn = aca::at(ingress, &["fqdn"]).ok()??.as_str()?;
        let name = id.rsplit('/').next()?.to_ascii_lowercase();
        let host = super::reader_inputs::aca_host(&name, desired["location"].as_str()?, domain)?;
        (fqdn == host).then_some((found, host))
    }

    /// A read-only comparison. A readiness probe can check the retained writer
    /// launch without adding a dispatchable body to its management client.
    pub(super) fn read_against(
        &self,
        resource: &str,
        writer: Option<(&KeyProvenance, &str)>,
    ) -> Result<Option<Observed>, ArmError> {
        let (kind, _) = resource_id::parse(resource).ok_or(ArmError::Unknown)?;
        let token = self.token().ok_or(ArmError::Unknown)?;
        let Some(found) = self.get(resource, &token).map_err(|_| ArmError::Unknown)? else {
            return Ok(None);
        };
        let owner = owner_tag(&found)?;
        // Our tag on a bound app proves nothing alone: our PUT is an upsert.
        if owner.is_some() && self.bound_app(resource) && !creator_matches(&found, &token) {
            return Err(ArmError::Unknown);
        }
        if let Some((p, fqdn)) = writer
            && (!p.observed(&found)
                || super::Served::fqdn_of(resource, &found).as_deref() != Some(fqdn))
        {
            return Err(ArmError::Unknown);
        }
        let provenance = writer.map(|(p, _)| p);
        let body = provenance
            .map(KeyProvenance::body)
            .or_else(|| self.body(resource));
        let config_digest = match body {
            Some(body) => digest::observed_digest(body, &found),
            None => UNMAPPED.into(),
        };
        let mut mounts = aca::storage_drift(body, &found)
            || aca::identity_drift(body, &found)
            || aca::secret_drift(body, &found);
        let revisions = match kind {
            Type::ContainerApp => match self.inventory_during(
                resource,
                &token,
                &found,
                provenance.map(WriterLaunch::Installer),
                None,
            ) {
                Some(listed) => {
                    // An inactive zero-replica revision serves nothing.
                    mounts |= listed
                        .iter()
                        .any(|(revision, _, mounted)| revision.active && *mounted);
                    Revisions::Complete(listed.into_iter().map(|(revision, ..)| revision).collect())
                }
                None => Revisions::Incomplete,
            },
            Type::ManagedEnvironment | Type::Storage => Revisions::NotApplicable,
        };
        if let Some(p) = provenance {
            p.check_storage(|id| self.get(id, &token))
                .map_err(|_| ArmError::Unknown)?;
        }
        Ok(Some(Observed {
            owner,
            config_digest,
            // A storage definition has no provisioning state.
            succeeded: kind == Type::Storage || state(&found).eq_ignore_ascii_case("Succeeded"),
            revisions,
            mounts,
        }))
    }
}

#[derive(Clone, Copy)]
enum WriterLaunch<'a> {
    Installer(&'a KeyProvenance),
    Successor(&'a Value),
}

/// A listed revision, whether ARM flags it active, and whether its listed
/// item declares storage other than the desired body's
/// ([`aca::storage_drift`]).
type Listed = (Revision, bool, bool);

/// Persisted provenance. Unknown/duplicate fields are not forward-compatible:
/// they require an adapter that can prove that version's observation semantics.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    api: String,
    deadline: u64,
    op: String,
    owner: String,
    started: u64,
}

impl Envelope {
    fn valid(&self) -> bool {
        self.api == API_VERSION
            && text(&self.owner)
            && text(&self.op)
            && self.started.checked_add(POLL_BUDGET_MS) == Some(self.deadline)
            && UNIX_EPOCH
                .checked_add(Duration::from_millis(self.deadline))
                .is_some()
    }

    fn persisted(&self) -> Option<String> {
        let encoded = format!("arm:1:{}", serde_json::to_string(self).ok()?);
        text(&encoded).then_some(encoded)
    }
}

enum Stored {
    Legacy { api: &'static str, op: String },
    V1(Envelope),
}

struct Observation<'a> {
    envelope: &'a Envelope,
    clock: &'a Clock,
}

impl Observation<'_> {
    fn remaining(&self) -> Result<Duration, ArmError> {
        let now = self.clock.now().ok_or(ArmError::Unknown)?;
        if now < self.envelope.started || now >= self.envelope.deadline {
            return Err(ArmError::Unknown);
        }
        Ok(Duration::from_millis(self.envelope.deadline - now))
    }
}

type ClockSource = dyn Fn() -> Option<(u64, Duration)> + Send + Sync;

pub(super) struct Clock {
    source: Box<ClockSource>,
    last: Mutex<Option<(u64, Duration, Duration)>>,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            source: Box::new(|| {
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_millis();
                Some((u64::try_from(millis).ok()?, freshness_clock::now()?))
            }),
            last: Mutex::new(None),
        }
    }
}

impl Clock {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn for_test(
        source: impl Fn() -> Option<(u64, Duration)> + Send + Sync + 'static,
    ) -> Self {
        Self {
            source: Box::new(source),
            last: Mutex::new(None),
        }
    }

    pub(super) fn now(&self) -> Option<u64> {
        let mut last = self.last.lock().ok()?;
        let (wall, instant) = (self.source)()?;
        let wall_time = Duration::from_millis(wall);
        let effective = match *last {
            Some((prior, effective, at)) => {
                if wall < prior {
                    return None;
                }
                let elapsed = instant.checked_sub(at)?;
                wall_time.max(effective.checked_add(elapsed)?)
            }
            None => wall_time,
        };
        *last = Some((wall, effective, instant));
        u64::try_from(effective.as_millis()).ok()
    }
}

/// An inner operation handle; new records wrap it in `arm:1:{json}`
/// carrying API, owner, original start and observation deadline. Legacy
/// strings remain decodable without rewriting their journal.
/// [`ArmClient::handle`] parses what
/// [`Handle::persisted`] formats. The persisted grammar:
///
/// ```text
/// handle   = "async:" url " " fallback      ; Azure-AsyncOperation monitor
///          | "location:" url " " fallback   ; Location monitor
///          | fallback
///          | "stop:" id                     ; until no revision is active
///          | "stop-failed:" id "@" code     ; a refused stop, terminal
/// fallback = "resource:" id                 ; its provisioning state
///          | "update:" id "@" digest        ; succeeded with what was sent
///          | "absent:" id                   ; until it is gone
/// ```
///
/// `id` is a resource ID `resource_id::parse` accepts (an app's, except for
/// `resource:` and `absent:`), `digest` the 64 lowercase hex digits of the
/// configuration digest sent and `code` a sanitized error code. A monitor
/// handle splits at its first space: `url` (under the base) never holds
/// one, as the `url` crate percent-encodes spaces, and neither does a
/// fallback, as `resource_id::parse` rejects them. `@` likewise occurs in
/// no ID, digest or code. A monitor whose complete envelope would exceed
/// 2048 bytes is dropped without changing the fallback or its provenance.
/// Untimed legacy uncertainty, profile drift and expiry require operator
/// reconciliation; none authorizes another Stop/Delete or releases a claim.
#[derive(Clone, Debug, PartialEq)]
enum Handle<'a> {
    Async(Url, Box<Handle<'a>>),
    Location(Url, Box<Handle<'a>>),
    Resource(&'a str, Type),
    Update(&'a str, &'a str),
    Absent(&'a str),
    Stop(&'a str),
    StopFailed(&'a str, &'a str),
}

impl Handle<'_> {
    fn persisted(&self) -> String {
        match self {
            Self::Async(url, fallback) => format!("{ASYNC}{url} {}", fallback.persisted()),
            Self::Location(url, fallback) => format!("{LOCATION}{url} {}", fallback.persisted()),
            Self::Resource(id, _) => format!("{RESOURCE}{id}"),
            Self::Update(id, digest) => format!("{UPDATE}{id}{AT}{digest}"),
            Self::Absent(id) => format!("{ABSENT}{id}"),
            Self::Stop(id) => format!("{STOP}{id}"),
            Self::StopFailed(id, code) => format!("{STOP_FAILED}{id}{AT}{code}"),
        }
    }
}

/// A monitor's fallback parsed back, never itself a monitor or a stop.
fn fallback(operation: &str) -> Option<Handle<'_>> {
    if let Some(id) = operation.strip_prefix(RESOURCE) {
        resource_id::parse(id).map(|(kind, _)| Handle::Resource(id, kind))
    } else if let Some(rest) = operation.strip_prefix(UPDATE) {
        let (id, digest) = rest.split_once(AT)?;
        let digest = Some(digest).filter(|digest| is_hex(digest, DIGEST_LEN))?;
        app(id).map(|id| Handle::Update(id, digest))
    } else {
        let id = operation.strip_prefix(ABSENT)?;
        resource_id::parse(id).map(|_| Handle::Absent(id))
    }
}

/// `id` when it is a valid container app ID.
fn app(id: &str) -> Option<&str> {
    let (kind, _) = resource_id::parse(id)?;
    (kind == Type::ContainerApp).then_some(id)
}

/// A Resource Manager response: its status and body
/// (`None` when it could not be read whole within [`BODY_MAX`]).
struct Reply {
    status: u16,
    body: Option<Vec<u8>>,
}

impl Reply {
    /// The body as an unambiguous JSON object, including nested fields.
    fn json(&self) -> Option<Value> {
        let UniqueJson(value) = serde_json::from_slice(self.body.as_deref()?).ok()?;
        value.is_object().then_some(value)
    }

    /// ARM's `error.code`, sanitized.
    fn code(&self) -> Option<String> {
        sanitize(self.json()?.get("error")?.get("code")?.as_str()?)
    }
}

/// `body` with our owner tag: refused unless it is an object whose tags,
/// if any, are an object without the reserved key in any case.
fn tagged(body: &Value, owner: &str) -> Result<Vec<u8>, ArmError> {
    let mut body = body.clone();
    let tags = body
        .as_object_mut()
        .and_then(|body| {
            body.entry("tags")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
        })
        .ok_or_else(|| refused("body_invalid"))?;
    if tags.keys().any(|key| key.eq_ignore_ascii_case(OWNER_TAG)) {
        return Err(refused("owner_tag_reserved"));
    }
    tags.insert(OWNER_TAG.into(), Value::String(owner.into()));
    Ok(body.to_string().into_bytes())
}

/// The tagged `body` with `secrets` as its `configuration.secrets`: refused
/// if the body already states any secret. Intermediate copies of the values
/// are wiped; the returned bytes are the request body.
fn with_secrets(body: Vec<u8>, secrets: &[(String, String)]) -> Result<Vec<u8>, ArmError> {
    let mut value: Value = serde_json::from_slice(&body).map_err(|_| refused("body_invalid"))?;
    let configuration = value
        .as_object_mut()
        .and_then(|body| {
            body.entry("properties")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
        })
        .and_then(|properties| {
            properties
                .entry("configuration")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
        })
        .ok_or_else(|| refused("body_invalid"))?;
    if configuration
        .keys()
        .any(|k| k.eq_ignore_ascii_case("secrets"))
    {
        return Err(refused("body_invalid"));
    }
    configuration.insert(
        "secrets".into(),
        Value::Array(
            secrets
                .iter()
                .map(|(name, value)| {
                    let mut entry = Map::new();
                    entry.insert("name".into(), Value::String(name.clone()));
                    entry.insert("value".into(), Value::String(value.clone()));
                    Value::Object(entry)
                })
                .collect(),
        ),
    );
    let sent = value.to_string().into_bytes();
    wipe_value(&mut value);
    Ok(sent)
}

/// The owner tag of a live resource, its key matched ASCII
/// case-insensitively; malformed or ambiguous tags are unknown.
fn owner_tag(found: &Value) -> Result<Option<String>, ArmError> {
    let tags = match found.get("tags") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(tags)) => tags,
        Some(_) => return Err(ArmError::Unknown),
    };
    let mut owners = tags
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(OWNER_TAG))
        .map(|(_, owner)| owner);
    match (owners.next(), owners.next()) {
        (None, _) => Ok(None),
        (Some(Value::String(owner)), None) => Ok(Some(owner.clone())),
        _ => Err(ArmError::Unknown),
    }
}

/// One listed revision of the app at `id` with its `active` flag, `None`
/// when malformed or not that app's: its name must be `prefix` (`{app}--`)
/// and a nonempty suffix, its ID, when listed, exactly
/// `{id}/revisions/{name}`, and its type, when listed, `REVISION_TYPE` (all
/// ASCII case-insensitively, as ARM compares them). It is active while
/// flagged or still running replicas; a missing replica count is malformed,
/// never zero. Its digest is the app's (`shadow`) with this revision's
/// template.
fn revision(
    item: &Value,
    id: &str,
    prefix: &str,
    shadow: &mut Value,
    body: Option<&Value>,
) -> Option<(Revision, bool)> {
    let name = item.get("name")?.as_str()?;
    let safe = |c: u8| c.is_ascii_alphanumeric() || c == b'-';
    let own = name.len() > prefix.len()
        && name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
    if !own || name.len() > NAME_MAX || !name.bytes().all(safe) {
        return None;
    }
    match item.get("id") {
        None => {}
        Some(Value::String(listed))
            if listed.eq_ignore_ascii_case(&format!("{id}/revisions/{name}")) => {}
        Some(_) => return None,
    }
    match item.get("type") {
        None => {}
        Some(Value::String(listed)) if listed.eq_ignore_ascii_case(REVISION_TYPE) => {}
        Some(_) => return None,
    }
    let properties = item.get("properties")?;
    let flagged = properties.get("active")?.as_bool()?;
    let count = properties.get("replicas")?;
    let replicas = count.as_u64().or_else(|| {
        count
            .as_f64()
            .filter(|n| *n >= 0.0 && n.fract() == 0.0)
            .map(|n| n as u64)
    })?;
    let template = properties.get("template").filter(|t| t.is_object())?;
    let config_digest = match body {
        Some(body) => {
            shadow
                .as_object_mut()?
                .entry("properties")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()?
                .insert("template".into(), template.clone());
            digest::observed_digest(body, shadow)
        }
        None => UNMAPPED.into(),
    };
    let revision = Revision {
        name: name.into(),
        active: flagged || replicas > 0,
        config_digest,
    };
    Some((revision, flagged))
}

/// A resource's `properties.provisioningState`, empty when absent.
fn state(found: &Value) -> &str {
    found
        .pointer("/properties/provisioningState")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// An ARM operation or provisioning state: `Failed` only for ARM's own
/// terminal failures; anything not terminal is still running.
fn terminal(state: &str, code: Option<String>) -> Poll {
    if state.eq_ignore_ascii_case("Succeeded") {
        Poll::Succeeded
    } else if state.eq_ignore_ascii_case("Failed") || state.eq_ignore_ascii_case("Canceled") {
        Poll::Failed(code.unwrap_or_else(|| state.into()))
    } else {
        Poll::Running
    }
}

/// An error code as `aca.rs` keeps one: ASCII letters, digits and `._-`,
/// at most [`CODE_MAX`] of them; `None` when nothing is left.
fn sanitize(code: &str) -> Option<String> {
    let code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(CODE_MAX)
        .collect();
    (!code.is_empty()).then_some(code)
}

/// Whether ARM records the principal of `token` (`Bearer <JWT>`) as the
/// creator of `found`: `systemData.createdByType` is `Application` and
/// `systemData.createdBy` equals the token's `appid` (v1) or `azp` (v2)
/// claim (ASCII case-insensitively). A live managed-identity create in
/// the isolated test RG recorded `createdByType: Application` and the
/// identity's client (app) ID, not its object ID (`oid`), which is
/// therefore never matched. The claims are read, not verified: the token
/// is our own, just issued by our identity endpoint. Anything missing or
/// malformed is no match. This names the identity only, never one
/// dispatch: see [`ArmClient::with_bound_creates`].
fn creator_matches(found: &Value, token: &str) -> bool {
    let Some(claims) = claims(token) else {
        return false;
    };
    let system = found.get("systemData");
    let field = |name: &str| {
        system
            .and_then(|data| data.get(name))
            .and_then(Value::as_str)
    };
    let service =
        field("createdByType").is_some_and(|kind| kind.eq_ignore_ascii_case("Application"));
    let Some(creator) = field("createdBy").filter(|creator| !creator.is_empty()) else {
        return false;
    };
    service
        && ["appid", "azp"].iter().any(|claim| {
            claims
                .get(*claim)
                .and_then(Value::as_str)
                .is_some_and(|ours| ours.eq_ignore_ascii_case(creator))
        })
}

/// The unverified claims of `token` (`Bearer <JWT>`): our own token, just
/// issued by our identity endpoint. `None` when malformed.
fn claims(token: &str) -> Option<Value> {
    use base64::Engine;
    token
        .strip_prefix("Bearer ")
        .and_then(|jwt| jwt.split('.').nth(1))
        .and_then(|payload| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(payload.trim_end_matches('='))
                .ok()
        })
        .and_then(|bytes| serde_json::from_slice::<UniqueJson>(&bytes).ok())
        .map(|UniqueJson(claims)| claims)
}

fn refused(code: &str) -> ArmError {
    ArmError::Refused(code.into())
}

impl ArmClient {
    /// The production writer key delivery transport
    /// ([`super::seed::custody::delivery`]): this adapter's bound create
    /// contract ([`Self::with_bound_creates`]), applied to the one
    /// value-bearing create of the writer app. Refused unless the adapter is
    /// bound to an operation and an isolation actuator
    /// ([`super::worker::delivery_arm`]). `owner` is the operation's tenant
    /// owner tag value.
    pub(super) fn key_delivery(&self, owner: &str) -> Result<KeyDelivery<'_>, ApiError> {
        if self.bound.is_none() || self.actuator.is_none() {
            return Err(super::conflict(
                "create_primitive_unproven",
                "writer key delivery needs an operation-bound adapter with a proven isolation actuator",
            ));
        }
        Ok(KeyDelivery {
            arm: self,
            owner: owner.into(),
            writer: std::sync::OnceLock::new(),
            absent: std::sync::atomic::AtomicBool::new(false),
            put: std::sync::atomic::AtomicBool::new(false),
            asked: std::sync::atomic::AtomicBool::new(false),
            associated: std::sync::OnceLock::new(),
            successor: None,
        })
    }
}

/// See [`ArmClient::key_delivery`]. It serves one writer app, the first one
/// asked for: a GET reads it (an app present but not recorded as created by
/// our identity is unknown, never present-and-ours), and one PUT, only
/// after this adapter read it absent, sends exactly the mapped profile body
/// with our owner tag and the exact key-only or installer secret inventory,
/// with a token of the proven actuator. Nothing is retried, redirected or resent.
///
/// ITEM-010: an installer's PUT is sent only after this adapter's one
/// identity read ([`super::seed::custody::delivery::Transport::associate`])
/// proved the writer's declared identity mapped under the PUT token's subject.
pub(super) struct KeyDelivery<'a> {
    arm: &'a ArmClient,
    owner: String,
    writer: std::sync::OnceLock<String>,
    absent: std::sync::atomic::AtomicBool,
    put: std::sync::atomic::AtomicBool,
    /// Whether the one identity read was asked for.
    asked: std::sync::atomic::AtomicBool,
    associated: std::sync::OnceLock<ManagementSubject>,
    /// ITEM-010: the pinned successor's six runtime files, in mount order:
    /// public file name, secret name and SHA-256 of the exact bytes. Only
    /// [`KeyDelivery::bind_successor`] sets it, once.
    successor: Option<[(&'static str, String, String); 6]>,
}

fn delivery_refused(detail: &'static str) -> ApiError {
    super::conflict("writer_key_delivery_refused", detail)
}

/// ITEM-010: the successor writer's generated volumes for `operation_id`,
/// in order: its data, its startup token, and its runtime Secret volume
/// naming exactly the six bound references
/// ([`super::seed::custody::runtime::successor::references`]).
fn successor_volumes(operation_id: &str) -> Option<Value> {
    let secrets: Vec<Value> = super::seed::custody::runtime::successor::references(operation_id)
        .into_iter()
        .map(|(path, name)| serde_json::json!({"secretRef": name, "path": path}))
        .collect();
    Some(serde_json::json!([
        {"name": "data", "storageType": "EmptyDir"},
        aca::seed_token_volume(operation_id)?,
        {"name": aca::seed_runtime_mount()["volumeName"], "storageType": "Secret", "secrets": secrets},
    ]))
}

fn association_unproven() -> ApiError {
    super::conflict(
        ASSOCIATION_UNPROVEN,
        "the workload identity mapping or management subject could not be confirmed; no app PUT was sent",
    )
}

/// ITEM-010: whether `body` declares exactly the one user-assigned identity
/// `identity` (by resource ID, in any letter case) and nothing else.
fn declares_only(body: &Value, identity: &super::reader_inputs::Identity) -> bool {
    identity.valid()
        && super::reader_inputs::identity(body)
            .is_ok_and(|id| id.eq_ignore_ascii_case(&identity.resource_id))
}

fn wipe_secrets(secrets: &mut Value) {
    if let Value::Array(secrets) = secrets {
        for secret in secrets {
            if let Some(Value::String(text)) = secret.get_mut("value").map(Value::take) {
                crate::crypto::wipe(&mut text.into_bytes());
            }
        }
    }
}

fn wipe_value(value: &mut Value) {
    if let Some(secrets) = value.pointer_mut("/properties/configuration/secrets") {
        wipe_secrets(secrets);
    }
}

impl KeyDelivery<'_> {
    /// ITEM-010: pins the successor's six runtime `files` of this adapter's
    /// operation, once, before anything is dispatched
    /// ([`super::worker::successor_delivery`]). Each must carry its
    /// generated public name and secret name, in mount order, with
    /// nonempty, bounded, duplicate-free JSON object bytes; only their
    /// hashes are kept. Its create then carries exactly those bytes and
    /// only for the matching successor profile.
    pub(in crate::server::tenant_provisioning) fn bind_successor(
        &mut self,
        files: &[super::seed::custody::runtime::FileProjection; 6],
    ) -> Result<(), ApiError> {
        use std::sync::atomic::Ordering;
        let dispatched = self.writer.get().is_some()
            || self.absent.load(Ordering::SeqCst)
            || self.put.load(Ordering::SeqCst)
            || self.asked.load(Ordering::SeqCst);
        if self.successor.is_some() || dispatched {
            return Err(delivery_refused(
                "a successor is bound once, before anything is dispatched",
            ));
        }
        let refused = || delivery_refused("not the operation's six bound successor runtime files");
        let operation = self.arm.bound.as_deref().ok_or_else(refused)?;
        let json = |bytes: &[u8]| {
            !bytes.is_empty()
                && bytes.len() as u64 <= crate::server::gateway_trust::MAX_CONFIG_BYTES
                && std::str::from_utf8(bytes).is_ok()
                && serde_json::from_slice::<UniqueJson>(bytes)
                    .is_ok_and(|v| v.0.as_object().is_some_and(|m| !m.is_empty()))
        };
        let mut pinned = Vec::with_capacity(files.len());
        let layout = super::seed::custody::runtime::successor::references(operation);
        for (file, (filename, secret)) in files.iter().zip(layout) {
            if file.filename != filename
                || file.secret_name != secret
                || !json(&file.bytes)
                || (filename == "writer-image-capacity.json"
                    && file.bytes.len() as u64
                        > crate::server::writer_authority::image::capacity::MAX_CAPACITY_FILE_BYTES)
            {
                return Err(refused());
            }
            pinned.push((filename, secret, super::sha256_hex(&file.bytes)));
        }
        self.successor = Some(pinned.try_into().map_err(|_| refused())?);
        Ok(())
    }

    /// ITEM-010: whether `profile`, the trusted mapped writer at `writer`,
    /// is exactly the pinned successor launch (no installer, no init
    /// container, the generated argv, env, mounts and volumes, its runtime
    /// volume naming exactly the `pinned` refs and paths), and `secrets`
    /// exactly its key, a fresh distinct token and the pinned file bytes.
    fn successor_matches(
        &self,
        writer: &str,
        profile: &Value,
        pinned: &[(&'static str, String, String); 6],
        secrets: &Value,
    ) -> bool {
        let Some(operation) = self.arm.bound.as_deref() else {
            return false;
        };
        let (Ok(reference), Some(token), Some((_, app))) = (
            aca::seed_key_reference(operation),
            aca::seed_token_name(operation),
            writer.rsplit_once('/'),
        ) else {
            return false;
        };
        let Some((key, _)) = reference.split_once('@') else {
            return false;
        };
        // `successor_bound` reads a live app: the profile itself, typed,
        // with its references as a name-only secret inventory.
        let mut names = Vec::new();
        if super::seed::custody::delivery::refs(profile, &mut names).is_none() {
            return false;
        }
        let mut shadow = profile.clone();
        let inventory = names
            .iter()
            .map(|name| serde_json::json!({"name": name}))
            .collect();
        let Some(configuration) = shadow
            .pointer_mut("/properties/configuration")
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        configuration.insert("secrets".into(), inventory);
        let Some(typed) = shadow.as_object_mut() else {
            return false;
        };
        typed.insert("type".into(), Value::from("Microsoft.App/containerApps"));
        let Ok(args) = super::seed::custody::runtime::successor::launch_args() else {
            return false;
        };
        let template = &profile["properties"]["template"];
        let main = &template["containers"][0];
        let env = main["env"].as_array().is_some_and(|env| {
            env.len() == 5
                && env[..4]
                    .iter()
                    .zip(aca::READER_PROJECTION_ENV)
                    .all(|(e, name)| {
                        e.as_object().is_some_and(|o| o.len() == 2)
                            && e["name"] == name
                            && e["value"].as_str().is_some_and(|v| !v.is_empty())
                    })
                && env[1]["value"] == app
                && env[2]["value"] == "writer"
                && env[3]["value"] == "1"
                && env[4]
                    == serde_json::json!({"name": "VLITE_ENCRYPTION_KEY_HEX", "secretRef": key})
        });
        let launch = aca::seed_install_operation(profile).is_none()
            && super::seed::custody::delivery::successor_bound(operation, writer, profile, &shadow)
                .is_some()
            && env
            && main["command"] == serde_json::json!(["/usr/local/bin/vlite-server"])
            && main["args"] == args
            && main["volumeMounts"]
                == serde_json::json!([
                    {"volumeName": "data", "mountPath": aca::READER_DATA_MOUNT},
                    aca::seed_token_mount(),
                    aca::seed_runtime_mount()
                ])
            && successor_volumes(operation).is_some_and(|volumes| template["volumes"] == volumes);
        let Some(sent) = secrets.as_array().filter(|s| s.len() == 2 + pinned.len()) else {
            return false;
        };
        let value = |i: usize, name: &str| {
            sent[i]
                .as_object()
                .filter(|o| o.len() == 2 && o.get("name").and_then(Value::as_str) == Some(name))
                .and_then(|o| o.get("value")?.as_str())
        };
        let fresh = value(0, key)
            .zip(value(1, &token))
            .is_some_and(|(key, token)| {
                super::is_hex(key, 64) && super::is_hex(token, 64) && key != token
            });
        let files = pinned.iter().enumerate().all(|(i, (_, name, hash))| {
            value(i + 2, name).is_some_and(|text| super::sha256_hex(text.as_bytes()) == *hash)
        });
        launch && fresh && files
    }

    /// The mapped, bound writer app `url` addresses, pinned on first use.
    fn writer(&self, url: &Url) -> Result<&str, ApiError> {
        use super::seed::custody::delivery::{API_VERSION as VERSION, BASE as PUBLIC};
        let prefix = format!("{PUBLIC}/");
        let id = url
            .as_str()
            .strip_suffix(&format!("?api-version={VERSION}"))
            .and_then(|rest| rest.strip_prefix(&prefix))
            .map(|path| format!("/{path}"))
            .filter(|id| url.as_str() == format!("{PUBLIC}{id}?api-version={VERSION}"))
            .ok_or_else(|| delivery_refused("not the public writer app URL"))?;
        if !self.arm.bound_app(&id) {
            return Err(super::conflict(
                "create_name_unbound",
                "writer key delivery addresses only an app name bound to this operation",
            ));
        }
        if self.arm.body(&id).is_none() {
            return Err(delivery_refused("the writer has no mapped profile body"));
        }
        let pinned = self.writer.get_or_init(|| id.clone());
        if *pinned != id {
            return Err(delivery_refused("one adapter delivers one writer"));
        }
        Ok(pinned)
    }

    fn get(&self, writer: &str) -> Result<Reply, ApiError> {
        let unknown = || {
            super::conflict(
                "writer_key_delivery_unconfirmed",
                "the writer app could not be read as absent or as created by our identity",
            )
        };
        let token = self.arm.token().ok_or_else(unknown)?;
        match self.arm.get(writer, &token) {
            Ok(None) => {
                self.absent.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(Reply {
                    status: 404,
                    body: Some(Vec::new()),
                })
            }
            Ok(Some(found)) if creator_matches(&found, &token) => Ok(Reply {
                status: 200,
                body: Some(found.to_string().into_bytes()),
            }),
            _ => Err(unknown()),
        }
    }

    /// The sent body, checked against the mapped profile; the bytes to send.
    fn checked(
        &self,
        writer: &str,
        request: &reqwest::blocking::Request,
    ) -> Result<Vec<u8>, ApiError> {
        let shape = || {
            delivery_refused(
                "the body does not match the retained writer profile and generated secret inventory",
            )
        };
        let bytes = request
            .body()
            .and_then(|body| body.as_bytes())
            .ok_or_else(shape)?
            .to_vec();
        let parsed = serde_json::from_slice::<UniqueJson>(&bytes).map(|UniqueJson(v)| v);
        let Ok(mut sent) = parsed else {
            let mut bytes = bytes;
            crate::crypto::wipe(&mut bytes);
            return Err(shape());
        };
        let secrets = sent
            .pointer("/properties/configuration/secrets")
            .cloned()
            .unwrap_or(Value::Null);
        let profile = self.arm.body(writer).ok_or_else(shape)?;
        let expected = tagged(profile, &self.owner)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .map(|mut expected| {
                expected["properties"]["configuration"]["secrets"] = secrets.clone();
                expected
            });
        // Candidate C: a profile declaring the exact generated installer
        // also receives its one bundle secret, second, and its writer's one
        // inert startup token third, followed by the main-only runtime files.
        let operation = aca::seed_install_operation(profile);
        let bundle = operation.as_deref().and_then(aca::seed_bundle_name);
        let token = operation.as_deref().and_then(aca::seed_token_name);
        let files = operation
            .as_deref()
            .map(super::seed::custody::runtime::layout);
        let count = files.as_ref().map_or(1, |files| 3 + files.len());
        let one = if let Some(pinned) = &self.successor {
            // A pinned successor is delivered only as itself: never as a
            // key-only or installer create.
            self.successor_matches(writer, profile, pinned, &secrets)
                .then_some(())
        } else {
            let mut refs = Vec::new();
            let valid_refs = super::seed::custody::delivery::refs(profile, &mut refs).is_some();
            secrets
                .as_array()
                .filter(|s| s.len() == count)
                .and_then(|s| {
                    let secret = s[0].as_object().filter(|o| o.len() == 2)?;
                    let name = secret.get("name")?.as_str()?;
                    let value = secret.get("value")?.as_str()?;
                    // An unbound successor must never fall back to key-only.
                    let key = !name.is_empty()
                        && Some(name) != bundle.as_deref()
                        && Some(name) != token.as_deref()
                        && super::is_hex(value, 64)
                        && valid_refs
                        && refs.contains(&name)
                        && (operation.is_some()
                            || (!aca::secret_volume(profile) && refs.iter().all(|r| *r == name)));
                    let installer = bundle.as_deref().is_none_or(|bundle| {
                        s[1].as_object().filter(|o| o.len() == 2).is_some_and(|o| {
                            o.get("name").and_then(Value::as_str) == Some(bundle)
                                && o.get("value").and_then(Value::as_str).is_some_and(|v| {
                                    (1..=super::seed::install::MAX_BUNDLE).contains(&v.len())
                                })
                                && refs.contains(&bundle)
                        })
                    });
                    let startup = token.as_deref().is_none_or(|token| {
                        s[2].as_object().filter(|o| o.len() == 2).is_some_and(|o| {
                            o.get("name").and_then(Value::as_str) == Some(token)
                                && o.get("value")
                                    .and_then(Value::as_str)
                                    .is_some_and(|v| super::is_hex(v, 64) && v != value)
                                && refs.contains(&token)
                        })
                    });
                    let runtime = files.as_ref().is_none_or(|files| {
                        s[3..].iter().zip(files).all(|(secret, (_, expected))| {
                            expected != name
                                && secret.as_object().is_some_and(|o| o.len() == 2)
                                && secret.get("name").and_then(Value::as_str)
                                    == Some(expected.as_str())
                                && refs.contains(&expected.as_str())
                                && secret
                                    .get("value")
                                    .and_then(Value::as_str)
                                    .is_some_and(|text| {
                                        text.len() as u64
                                            <= crate::server::gateway_trust::MAX_CONFIG_BYTES
                                            && serde_json::from_str::<UniqueJson>(text).is_ok_and(
                                                |v| v.0.as_object().is_some_and(|m| !m.is_empty()),
                                            )
                                    })
                        })
                    });
                    (key && installer && startup && runtime).then_some(())
                })
        };
        let matched = one.is_some() && expected.as_ref() == Some(&sent);
        wipe_value(&mut sent);
        if let Some(mut expected) = expected {
            wipe_value(&mut expected);
        }
        let mut secrets = secrets;
        wipe_secrets(&mut secrets);
        if !matched {
            let mut bytes = bytes;
            crate::crypto::wipe(&mut bytes);
            return Err(shape());
        }
        Ok(bytes)
    }

    fn put(
        &self,
        writer: &str,
        request: &reqwest::blocking::Request,
        confirm: Option<&dyn Fn() -> Result<(), ApiError>>,
    ) -> Result<Reply, ApiError> {
        use std::sync::atomic::Ordering;
        if self.successor.is_some() != confirm.is_some() {
            return Err(delivery_refused(
                "only a successor needs a dispatch witness",
            ));
        }
        if !self.absent.load(Ordering::SeqCst) {
            return Err(delivery_refused("the writer was not read absent first"));
        }
        let mut bytes = self.checked(writer, request)?;
        if self.put.swap(true, Ordering::SeqCst) {
            crate::crypto::wipe(&mut bytes);
            return Err(delivery_refused("the one create was already sent"));
        }
        let unknown = || {
            super::conflict(
                "writer_key_delivery_unconfirmed",
                "the writer create may have been applied; reconcile it read-only",
            )
        };
        let Some(token) = self.arm.token() else {
            crate::crypto::wipe(&mut bytes);
            return Err(super::conflict(
                "token_unavailable",
                "no management token; nothing was sent",
            ));
        };
        let actuator = self.arm.actuator.as_deref().unwrap_or_default();
        let oid =
            claims(&token).and_then(|c| c.get("oid").and_then(Value::as_str).map(str::to_owned));
        if !oid.is_some_and(|oid| oid.eq_ignore_ascii_case(actuator)) {
            crate::crypto::wipe(&mut bytes);
            return Err(super::conflict(
                "actuator_identity_mismatch",
                "the management token does not carry the proven isolation actuator; nothing was sent",
            ));
        }
        if (self.successor.is_some()
            || self
                .arm
                .body(writer)
                .and_then(aca::seed_install_operation)
                .is_some())
            && !self
                .associated
                .get()
                .is_some_and(|proven| ManagementSubject::of(&token).as_ref() == Some(proven))
        {
            crate::crypto::wipe(&mut bytes);
            return Err(association_unproven());
        }
        let request = self
            .arm
            .http
            .put(self.arm.url(writer, ""))
            .header("authorization", &token)
            .header("content-type", "application/json");
        if let Some(confirm) = confirm
            && let Err(error) = confirm()
        {
            crate::crypto::wipe(&mut bytes);
            return Err(error);
        }
        // The client consumes and drops the body; reqwest cannot wipe it.
        let response = request.body(bytes).send().map_err(|_| unknown())?;
        let status = response.status().as_u16();
        Ok(Reply {
            status,
            body: azure::read_limited(response, BODY_MAX).ok(),
        })
    }
}

impl super::seed::custody::delivery::sealed::Sealed for KeyDelivery<'_> {}

impl super::seed::custody::delivery::Transport for KeyDelivery<'_> {
    fn storage(&self, id: &str) -> Result<Option<Value>, String> {
        if !matches!(resource_id::parse(id), Some((Type::Storage, _))) {
            return Err("storage_invalid".into());
        }
        let token = self.arm.token().ok_or("token_unavailable")?;
        self.arm.get(id, &token)
    }

    fn send(
        &self,
        request: reqwest::blocking::Request,
        confirm: Option<&dyn Fn() -> Result<(), ApiError>>,
    ) -> Result<super::seed::custody::delivery::Reply, ApiError> {
        let writer = self.writer(request.url())?;
        let reply = match *request.method() {
            reqwest::Method::GET if request.body().is_none() && confirm.is_none() => {
                self.get(writer)?
            }
            reqwest::Method::PUT => self.put(writer, &request, confirm)?,
            _ => return Err(delivery_refused("only one GET or the one PUT")),
        };
        Ok(super::seed::custody::delivery::Reply {
            status: reply.status,
            bytes: reply.body.unwrap_or_default(),
        })
    }

    /// ITEM-010: the one identity read of this adapter, by
    /// [`ArmClient::associated`] with a token of the proven actuator, for
    /// the writer app `url` addresses; asked again, refused unread. Nothing
    /// else is sent; an installer's PUT needs it to have passed.
    fn associate(
        &self,
        url: &Url,
        identity: &super::reader_inputs::Identity,
    ) -> Result<(), ApiError> {
        use std::sync::atomic::Ordering;
        let writer = self.writer(url)?;
        let declared = self
            .arm
            .body(writer)
            .ok_or_else(|| delivery_refused("the writer has no mapped profile body"))?;
        if self.asked.swap(true, Ordering::SeqCst) {
            return Err(delivery_refused("the identity is read once"));
        }
        let subject = self.arm.associated(identity, declared)?;
        self.associated
            .set(subject)
            .map_err(|_| association_unproven())
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) use tests::{
    ReaderAttempt, record_reader_attempt, record_reader_fleet, record_reader_origins,
    record_successor_attempt, record_successor_inventory, record_successor_replica,
    record_writer_inventory, record_writer_origin, refuse_successor_attempt,
};

#[cfg(test)]
mod tests {
    use super::super::aca::Driver;
    use super::super::guard::Guards;
    use super::super::{
        Action, ActuatorStopped, DataDisposition, Decision, Intent, Objects, Operations, Payload,
        Snapshot, StepOutcome, activate, admin, request_cancel, reserve, sha256_hex,
    };
    use super::*;
    use crate::server::cloud_backup::fake::Memory;
    use crate::server::control_state::{Route, Slot};
    use crate::server::{credentials, tenants};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    const SCOPE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App";
    const OWNER: &str = "vlite-tenant:t-1";
    const IMAGE: &str = "example.azurecr.io/vlite:1";
    const CLIENT_ID: &str = "01234567-89ab-cdef-0123-456789abcdef";
    /// The management token request the fake identity endpoint expects.
    const TOKEN: &str =
        "GET /msi/token?api-version=2019-08-01&resource=https%3A%2F%2Fmanagement.azure.com%2F";

    // --------------------------------------------------------- fake ARM

    /// One scripted exchange: the expected `METHOD target` and the raw
    /// response; `None` drops the connection unanswered.
    struct Step {
        line: String,
        answer: Option<String>,
        before_reply: Option<Box<dyn FnOnce() + Send>>,
    }

    /// A request as the fake received it (header names lowercased).
    struct Seen {
        line: String,
        headers: BTreeMap<String, String>,
        body: Vec<u8>,
    }

    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.get(name).map(String::as_str)
        }
    }

    /// A loopback HTTP/1.1 server (ARM and the platform identity endpoint)
    /// answering its script in order, one request per connection; a request
    /// off the script gets a 500.
    struct Fake {
        base: String,
        script: Vec<String>,
        thread: JoinHandle<Vec<Seen>>,
    }

    impl Fake {
        /// Stops the server; asserts it saw exactly the scripted requests.
        fn finish(self) -> Vec<Seen> {
            TcpStream::connect(self.base.trim_start_matches("http://")).unwrap();
            let seen = self.thread.join().unwrap();
            let lines: Vec<&str> = seen.iter().map(|s| s.line.as_str()).collect();
            assert_eq!(lines, self.script);
            seen
        }
    }

    fn bind() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        (listener, base)
    }

    fn serve(listener: TcpListener, steps: Vec<Step>) -> Fake {
        let base = format!("http://{}", listener.local_addr().unwrap());
        let script = steps.iter().map(|step| step.line.clone()).collect();
        let thread = std::thread::spawn(move || {
            let mut steps = steps.into_iter();
            let mut seen = Vec::new();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let line = line
                    .trim_end()
                    .rsplit_once(' ')
                    .map_or("", |(line, _)| line)
                    .to_owned();
                let mut headers = BTreeMap::new();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
                    }
                }
                let length = headers
                    .get("content-length")
                    .map_or(0, |n| n.parse().unwrap());
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let answer = match steps.next() {
                    Some(step) if step.line == line => {
                        if let Some(hook) = step.before_reply {
                            hook();
                        }
                        step.answer
                    }
                    _ => Some(reply(500, &[], "")),
                };
                seen.push(Seen {
                    line,
                    headers,
                    body,
                });
                if let Some(answer) = answer {
                    let _ = stream.write_all(answer.as_bytes());
                }
            }
            seen
        });
        Fake {
            base,
            script,
            thread,
        }
    }

    /// A raw response that closes its connection.
    fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> String {
        let mut response = format!("HTTP/1.1 {status} Fake\r\nconnection: close\r\n");
        for (name, value) in headers {
            response.push_str(&format!("{name}: {value}\r\n"));
        }
        if status != 204 {
            response.push_str(&format!(
                "content-type: application/json\r\ncontent-length: {}\r\n",
                body.len()
            ));
        }
        response.push_str("\r\n");
        response.push_str(body);
        response
    }

    fn ok(body: Value) -> String {
        reply(200, &[], &body.to_string())
    }

    fn status(code: u16) -> String {
        reply(code, &[], "")
    }

    fn arm_error(code: u16, error: &str) -> String {
        let body = json!({"error": {"code": error, "message": "details"}});
        reply(code, &[], &body.to_string())
    }

    fn on(line: impl Into<String>, answer: String) -> Step {
        Step {
            line: line.into(),
            answer: Some(answer),
            before_reply: None,
        }
    }

    fn dropped(line: impl Into<String>) -> Step {
        Step {
            line: line.into(),
            answer: None,
            before_reply: None,
        }
    }

    fn token() -> Step {
        on(
            TOKEN,
            ok(json!({"access_token": "arm-token", "expires_on": "99999999999"})),
        )
    }

    /// `METHOD {path}?api-version=…` as ARM receives it.
    fn line(method: &str, path: &str) -> String {
        format!("{method} {path}?api-version={API_VERSION}")
    }

    // --------------------------------------------------------- fixtures

    fn app(name: &str) -> String {
        format!("{SCOPE}/containerApps/{name}")
    }

    fn template(image: &str) -> Value {
        json!({
            "containers": [
                {"name": "vlite", "image": image, "resources": {"cpu": 0.5, "memory": "1Gi"}}
            ],
            "scale": {"minReplicas": 1, "maxReplicas": 1}
        })
    }

    /// The profile body of app-1.
    fn desired(image: &str) -> Value {
        json!({
            "location": "westus2",
            "tags": {"team": "data"},
            "properties": {
                "environmentId": format!("{SCOPE}/managedEnvironments/env-1"),
                "configuration": {"activeRevisionsMode": "Single"},
                "template": template(image)
            }
        })
    }

    /// `desired(image)` as ARM answers it: a display location, a recased
    /// ID, a float integer, server-filled fields and maybe an owner tag.
    fn found(image: &str, owner: Option<&str>) -> Value {
        let mut echo = desired(image);
        echo["id"] = json!(app("app-1"));
        echo["name"] = json!("app-1");
        echo["location"] = json!("West US 2");
        echo["systemData"] = json!({"createdBy": "someone@example.com"});
        let properties = &mut echo["properties"];
        properties["provisioningState"] = json!("Succeeded");
        properties["environmentId"] =
            json!(format!("{SCOPE}/managedEnvironments/env-1").to_ascii_uppercase());
        properties["latestRevisionName"] = json!("app-1--r2");
        properties["template"]["containers"][0]["resources"]["ephemeralStorage"] = json!("2Gi");
        properties["template"]["scale"]["minReplicas"] = json!(1.0);
        if let Some(owner) = owner {
            echo["tags"]["vlite-tenant"] = json!(owner);
        }
        echo
    }

    /// A revision list entry, listed under the app its name starts with.
    fn entry(name: &str, active: bool, replicas: u64, image: &str) -> Value {
        let weight = if active { 100 } else { 0 };
        let owner = name.split_once("--").map_or(name, |(owner, _)| owner);
        json!({
            "id": format!("{}/revisions/{name}", app(owner)),
            "name": name,
            "type": "Microsoft.App/containerApps/revisions",
            "properties": {
                "active": active,
                "replicas": replicas,
                "trafficWeight": weight,
                "template": template(image)
            }
        })
    }

    fn page(items: Vec<Value>, next: Option<&str>) -> String {
        let mut page = json!({ "value": items });
        if let Some(next) = next {
            page["nextLink"] = json!(next);
        }
        ok(page)
    }

    fn adapter(base: &str, bodies: Vec<(String, Value)>, client_id: Option<&str>) -> ArmClient {
        let identity = IdentitySource::Platform {
            endpoint: format!("{base}/msi/token"),
            header: "hdr-secret".into(),
        };
        let bodies = bodies.into_iter().collect();
        let mut arm =
            ArmClient::for_test(base, bodies, identity, client_id.map(str::to_owned)).unwrap();
        arm.clock = Clock {
            source: Box::new(|| Some((START, Duration::ZERO))),
            last: Mutex::new(None),
        };
        arm
    }

    fn mapped(id: &str) -> Vec<(String, Value)> {
        vec![(id.to_owned(), desired(IMAGE))]
    }

    fn call(id: &str, verb: Verb) -> Call {
        Call {
            resource: id.to_owned(),
            owner: OWNER.to_owned(),
            verb,
        }
    }

    fn create() -> Verb {
        Verb::Put {
            config_digest: digest::config_digest(&desired(IMAGE)),
        }
    }

    fn update() -> Verb {
        Verb::Update {
            config_digest: digest::config_digest(&desired(IMAGE)),
        }
    }

    const START: u64 = 1_700_000_000_000;
    const DEADLINE: u64 = START + 1_800_000;

    fn v1(op: impl AsRef<str>) -> String {
        format!(
            "arm:1:{}",
            json!({"api": API_VERSION, "owner": OWNER, "started": START,
                "deadline": DEADLINE, "op": op.as_ref()})
        )
    }

    #[derive(Clone)]
    struct TestClock {
        sample: std::sync::Arc<Mutex<Option<(u64, Duration)>>>,
    }

    impl TestClock {
        fn install(arm: &mut ArmClient, now: u64) -> Self {
            let clock = Self {
                sample: std::sync::Arc::new(Mutex::new(Some((now, Duration::ZERO)))),
            };
            let source = clock.clone();
            arm.clock = Clock {
                source: Box::new(move || *source.sample.lock().unwrap()),
                last: Mutex::new(None),
            };
            clock
        }

        fn set(&self, now: u64) {
            self.sample.lock().unwrap().as_mut().unwrap().0 = now;
        }

        fn during(&self, mut step: Step, now: u64) -> Step {
            let clock = self.clone();
            step.before_reply = Some(Box::new(move || clock.set(now)));
            step
        }
    }

    fn envelope(handle: &str) -> Value {
        serde_json::from_str(handle.strip_prefix("arm:1:").unwrap()).unwrap()
    }

    #[test]
    fn v1_handles_round_trip_every_operation_and_stamp_the_arm_api() {
        let (listener, base) = bind();
        let id = app("app-1");
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let storage = format!("{env}/storages/share-1");
        let fake = serve(listener, vec![]);
        let arm = adapter(&base, mapped(&id), None);
        let metadata = envelope(&v1(format!("absent:{id}")));
        assert_eq!(metadata["api"], API_VERSION);
        assert_eq!(metadata["owner"], OWNER);
        assert_eq!(metadata["started"], START);
        assert_eq!(metadata["deadline"], DEADLINE);
        let digest = digest::config_digest(&desired(IMAGE));
        let mut operations = vec![format!("stop:{id}"), format!("stop-failed:{id}@Conflict")];
        for op in [
            format!("resource:{id}"),
            format!("resource:{env}"),
            format!("resource:{storage}"),
            format!("update:{id}@{digest}"),
            format!("absent:{id}"),
            format!("absent:{storage}"),
        ] {
            operations.push(format!("async:{base}/operations/x?api-version=opaque {op}"));
            operations.push(format!("location:{base}/operations/x {op}"));
            operations.push(op);
        }
        for op in operations {
            let encoded = v1(&op);
            let decoded = arm.decode(&encoded).unwrap();
            let Stored::V1(decoded) = decoded else {
                panic!("versioned handle decoded as legacy");
            };
            assert_eq!(arm.handle(&decoded.op).unwrap().persisted(), op);
            assert_eq!(envelope(&decoded.persisted().unwrap()), envelope(&encoded));
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn legacy_handles_decode_without_rewriting_the_journal() {
        use super::super::{Journal, SCHEMA};
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let storage = format!("{env}/storages/share-1");
        let mut operations = vec![None];
        operations.extend(all_operations(&base, &id).into_iter().map(Some));
        for resource in [env, storage] {
            for op in [format!("resource:{resource}"), format!("absent:{resource}")] {
                operations.push(Some(format!("async:{base}/op {op}")));
                operations.push(Some(format!("location:{base}/op {op}")));
                operations.push(Some(op));
            }
        }
        for operation in operations {
            let mut original = json!({
                "schema": SCHEMA, "operation_id": "old-operation", "generation": 1,
                "attempt": "old-worker", "closed": false,
                "steps": [{"sequence": 1, "attempt": "old-worker",
                    "action": {"resource": id, "operation": "delete",
                        "request_digest": "a".repeat(64), "destructive": true},
                    "outcome": {"state": "uncertain"}}]
            });
            if let Some(op) = &operation {
                original["steps"][0]["arm_operation"] = json!(op);
                assert!(matches!(
                    arm.decode(op),
                    Some(Stored::Legacy {
                        api: LEGACY_API_VERSION,
                        ..
                    })
                ));
            }
            let loaded: Journal = serde_json::from_value(original.clone()).unwrap();
            assert_eq!(serde_json::to_value(loaded).unwrap(), original);
            original["steps"][0]["outcome"] = json!({"state": "settled", "observed": "deleted"});
            original["closed"] = json!(true);
            let settled: Journal = serde_json::from_value(original.clone()).unwrap();
            assert_eq!(serde_json::to_value(settled).unwrap(), original);
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn unsupported_handle_schema_or_api_is_unknown_before_token_acquisition() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let valid = v1(format!("resource:{id}"));
        let mut invalid = vec![valid.replacen("arm:1:", "arm:2:", 1)];
        for (key, value) in [
            ("api", json!("2099-01-01")),
            ("owner", json!("bad\nowner")),
            ("started", json!("yesterday")),
            ("started", json!(u64::MAX)),
            ("deadline", json!(START - 1)),
            ("extra", json!(true)),
            ("op", json!(valid)),
            (
                "op",
                json!(format!("async:http://foreign.invalid/op resource:{id}")),
            ),
        ] {
            let mut changed = envelope(&valid);
            changed[key] = value;
            invalid.push(format!("arm:1:{changed}"));
        }
        for key in ["api", "owner", "started", "deadline", "op"] {
            let mut changed = envelope(&valid);
            changed.as_object_mut().unwrap().remove(key);
            invalid.push(format!("arm:1:{changed}"));
        }
        invalid.push(valid.replacen('{', "{\"api\":\"2026-07-01\",", 1));
        for op in invalid {
            assert_eq!(arm.poll(&op), Err(ArmError::Unknown), "{op}");
        }
        assert!(fake.finish().is_empty());
    }

    /// A persisted handle is at most 2048 bytes; a longer one (however
    /// it got into a journal) is unknown before any token or request.
    #[test]
    fn a_persisted_handle_is_bounded_before_any_request() {
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![token(), on(line("GET", &app("app-1")), status(404))],
        );
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let mut metadata = envelope(&v1(format!("absent:{id}")));
        let size = v1(format!("absent:{id}")).len();
        metadata["owner"] = json!(format!("{OWNER}{}", "x".repeat(2048 - size)));
        let handle = format!("arm:1:{metadata}");
        assert_eq!(handle.len(), 2048);
        assert!(arm.decode(&handle).is_some());
        metadata["owner"] = json!(format!("{}x", metadata["owner"].as_str().unwrap()));
        let over = format!("arm:1:{metadata}");
        assert!(arm.decode(&over).is_none());
        assert_eq!(arm.poll(&over), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&format!("{handle} ")), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        assert_eq!(fake.finish().len(), 2);
    }

    fn profile_drift_is_unknown(bodies: Vec<Value>, monitors: bool) {
        let (listener, base) = bind();
        let id = app("app-1");
        let fake = serve(listener, vec![]);
        // An update persisted under the original profile.
        let op = format!("update:{id}@{}", digest::config_digest(&desired(IMAGE)));
        for body in bodies {
            let arm = adapter(&base, vec![(id.clone(), body)], None);
            let handles = if monitors {
                vec![
                    format!("async:{base}/operations/succeeded {op}"),
                    format!("location:{base}/operations/succeeded {op}"),
                ]
            } else {
                vec![op.clone()]
            };
            for handle in handles {
                assert_eq!(arm.poll(&v1(handle)), Err(ArmError::Unknown));
            }
        }
        let arm = adapter(&base, vec![], None);
        for handle in [
            op.clone(),
            format!("async:{base}/operations/succeeded {op}"),
            format!("location:{base}/operations/succeeded {op}"),
        ] {
            assert_eq!(arm.poll(&v1(handle)), Err(ArmError::Unknown));
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn an_update_with_a_changed_profile_shape_is_unknown_before_any_request() {
        let mut added = desired(IMAGE);
        added["properties"]["configuration"]["ingress"] = json!({"external": false});
        let mut removed = desired(IMAGE);
        removed["properties"]
            .as_object_mut()
            .unwrap()
            .remove("configuration");
        let mut array = desired(IMAGE);
        array["properties"]["template"]["containers"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "sidecar", "image": "example.azurecr.io/sidecar:1"}));
        profile_drift_is_unknown(vec![added, removed, array], false);
    }

    #[test]
    fn an_update_with_value_only_profile_drift_is_explicitly_unknown() {
        let mut replicas = desired(IMAGE);
        replicas["properties"]["template"]["scale"]["minReplicas"] = json!(2);
        profile_drift_is_unknown(vec![desired("example.azurecr.io/other:2"), replicas], false);
    }

    #[test]
    fn update_monitors_cannot_bypass_the_profile_digest_guard() {
        profile_drift_is_unknown(vec![desired("example.azurecr.io/other:2")], true);
    }

    #[test]
    fn an_update_with_the_original_profile_keeps_exact_poll_semantics() {
        an_update_succeeds_only_on_the_desired_configuration();
    }

    fn invalid_owners() -> Vec<Value> {
        let mut missing_tags = found(IMAGE, None);
        missing_tags.as_object_mut().unwrap().remove("tags");
        let mut null_tags = found(IMAGE, None);
        null_tags["tags"] = Value::Null;
        let mut null_owner = found(IMAGE, None);
        null_owner["tags"][OWNER_TAG] = Value::Null;
        let mut number = found(IMAGE, None);
        number["tags"][OWNER_TAG] = json!(7);
        let mut duplicate = found(IMAGE, Some(OWNER));
        duplicate["tags"]["VLITE-TENANT"] = json!(OWNER);
        vec![
            missing_tags,
            null_tags,
            null_owner,
            number,
            duplicate,
            found(IMAGE, None),
            found(IMAGE, Some("vlite-tenant:foreign")),
        ]
    }

    #[test]
    fn an_absent_handle_rechecks_the_recorded_owner_when_a_name_is_reused() {
        let (listener, base) = bind();
        let id = app("app-1");
        let fake = serve(
            listener,
            vec![
                token(),
                on(
                    line("GET", &id),
                    ok(found(IMAGE, Some("vlite-tenant:foreign"))),
                ),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("absent:{id}"));
        assert_eq!(envelope(&handle)["owner"], OWNER);
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    #[test]
    fn an_absent_handle_rejects_missing_ambiguous_or_malformed_owners() {
        let (listener, base) = bind();
        let id = app("app-1");
        let invalid = invalid_owners();
        let mut steps = vec![token()];
        steps.extend(
            invalid
                .iter()
                .cloned()
                .map(|body| on(line("GET", &id), ok(body))),
        );
        let mut recased = found(IMAGE, None);
        recased["tags"]["VLite-Tenant"] = json!(OWNER);
        steps.push(on(line("GET", &id), ok(recased)));
        let fake = serve(listener, steps);
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("absent:{id}"));
        for _ in invalid {
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        }
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        fake.finish();
    }

    #[test]
    fn a_successful_delete_monitor_still_requires_owned_absence_readback() {
        for asynchronous in [true, false] {
            let (listener, base) = bind();
            let id = app("app-1");
            let terminal = || {
                if asynchronous {
                    ok(json!({"status": "Succeeded"}))
                } else {
                    status(204)
                }
            };
            let running = if asynchronous {
                ok(json!({"status": "Running"}))
            } else {
                status(202)
            };
            let failed = if asynchronous {
                ok(json!({"status": "Failed", "error": {"code": "Conflict"}}))
            } else {
                arm_error(409, "Conflict")
            };
            let fake = serve(
                listener,
                vec![
                    token(),
                    on("GET /operations/delete", terminal()),
                    on(
                        line("GET", &id),
                        ok(found(IMAGE, Some("vlite-tenant:foreign"))),
                    ),
                    on("GET /operations/delete", terminal()),
                    on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                    on("GET /operations/delete", terminal()),
                    on(line("GET", &id), status(404)),
                    on("GET /operations/delete", running),
                    on("GET /operations/delete", failed),
                ],
            );
            let arm = adapter(&base, mapped(&id), None);
            let prefix = if asynchronous { ASYNC } else { LOCATION };
            let handle = v1(format!("{prefix}{base}/operations/delete absent:{id}"));
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
            assert_eq!(arm.poll(&handle), Ok(Poll::Running));
            assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
            assert_eq!(arm.poll(&handle), Ok(Poll::Running));
            assert_eq!(arm.poll(&handle), Ok(Poll::Failed("Conflict".into())));
            fake.finish();
        }
    }

    #[test]
    fn a_stop_handle_never_proves_a_foreign_replacement_stopped() {
        let (listener, base) = bind();
        let id = app("app-1");
        let invalid = invalid_owners();
        let mut steps = vec![token()];
        steps.extend(
            invalid
                .iter()
                .cloned()
                .map(|body| on(line("GET", &id), ok(body))),
        );
        for replicas in [1, 0] {
            steps.push(on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))));
            steps.push(on(
                line("GET", &format!("{id}/revisions")),
                page(vec![entry("app-1--r1", false, replicas, IMAGE)], None),
            ));
        }
        let fake = serve(listener, steps);
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("stop:{id}"));
        for _ in invalid {
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        }
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        fake.finish();
    }

    #[test]
    fn legacy_destructive_handles_never_infer_the_expected_owner() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        for op in [format!("absent:{id}"), format!("stop:{id}")] {
            assert_eq!(arm.poll(&op), Err(ArmError::Unknown));
        }
        assert!(fake.finish().is_empty());
    }

    fn all_operations(base: &str, id: &str) -> Vec<String> {
        let mut operations = vec![format!("stop:{id}"), format!("stop-failed:{id}@Conflict")];
        for fallback in [
            format!("resource:{id}"),
            format!("update:{id}@{}", digest::config_digest(&desired(IMAGE))),
            format!("absent:{id}"),
        ] {
            operations.push(format!("async:{base}/operations/x {fallback}"));
            operations.push(format!("location:{base}/operations/x {fallback}"));
            operations.push(fallback);
        }
        operations
    }

    #[test]
    fn a_poll_deadline_expires_to_unknown_at_the_exact_boundary() {
        let id = app("app-1");
        for index in 0..11 {
            let (listener, base) = bind();
            let op = all_operations(&base, &id).swap_remove(index);
            let mut arm = adapter(&base, mapped(&id), None);
            let clock = TestClock::install(&mut arm, START);
            let mut steps = vec![];
            if !op.starts_with(STOP_FAILED) {
                steps.push(token());
            }
            if op.starts_with(ASYNC) {
                steps.push(clock.during(
                    on("GET /operations/x", ok(json!({"status": "Running"}))),
                    DEADLINE - 1,
                ));
            } else if op.starts_with(LOCATION) {
                steps.push(clock.during(on("GET /operations/x", status(202)), DEADLINE - 1));
            } else if op.starts_with(STOP) {
                steps.push(on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))));
                steps.push(clock.during(
                    on(
                        line("GET", &format!("{id}/revisions")),
                        page(vec![entry("app-1--r1", false, 0, IMAGE)], None),
                    ),
                    DEADLINE - 1,
                ));
            } else if !op.starts_with(STOP_FAILED) {
                steps.push(clock.during(
                    on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                    DEADLINE - 1,
                ));
            }
            let fake = serve(listener, steps);
            let expected = if op.starts_with(STOP_FAILED) {
                clock.set(DEADLINE - 1);
                Poll::Failed("Conflict".into())
            } else if op.starts_with(STOP) || op.starts_with(RESOURCE) || op.starts_with(UPDATE) {
                Poll::Succeeded
            } else {
                Poll::Running
            };
            assert_eq!(arm.poll(&v1(&op)), Ok(expected), "{op}");
            assert_eq!(arm.clock.now(), Some(DEADLINE - 1));
            for now in [DEADLINE, DEADLINE + 1] {
                clock.set(now);
                assert_eq!(arm.poll(&v1(&op)), Err(ArmError::Unknown), "{op} at {now}");
                let mut uncached = adapter(&base, mapped(&id), None);
                TestClock::install(&mut uncached, now);
                assert_eq!(uncached.poll(&v1(&op)), Err(ArmError::Unknown));
            }
            fake.finish();
        }
    }

    #[test]
    fn a_poll_deadline_survives_adapter_restart() {
        let (listener, base) = bind();
        let id = app("app-1");
        let mut restarted = adapter(&base, mapped(&id), None);
        let clock = TestClock::install(&mut restarted, DEADLINE - 1000);
        let fake = serve(
            listener,
            vec![
                token(),
                clock.during(on(line("GET", &id), status(404)), DEADLINE - 1),
            ],
        );
        let handle = v1(format!("absent:{id}"));
        let persisted = serde_json::to_string(&handle).unwrap();
        let loaded: String = serde_json::from_str(&persisted).unwrap();
        assert_eq!(restarted.poll(&loaded), Ok(Poll::Succeeded));
        assert_eq!(restarted.clock.now(), Some(DEADLINE - 1));
        clock.set(DEADLINE);
        assert_eq!(restarted.poll(&loaded), Err(ArmError::Unknown));
        assert_eq!(loaded, handle);
        let mut expired_restart = adapter(&base, mapped(&id), None);
        TestClock::install(&mut expired_restart, DEADLINE);
        assert_eq!(expired_restart.poll(&loaded), Err(ArmError::Unknown));
        fake.finish();
    }

    #[test]
    fn a_response_crossing_the_poll_deadline_cannot_prove_completion() {
        for crossing in [
            "identity",
            "monitor",
            "monitor_failure",
            "location",
            "location_failure",
            "resource",
            "resource_failure",
            "inventory",
            "fallback",
        ] {
            let (listener, base) = bind();
            let id = app("app-1");
            let mut arm = adapter(&base, mapped(&id), None);
            let clock = TestClock::install(&mut arm, START);
            let mut steps = vec![];
            let handle = match crossing {
                "identity" => {
                    steps.push(clock.during(token(), DEADLINE));
                    v1(format!("resource:{id}"))
                }
                "monitor" | "monitor_failure" => {
                    steps.push(token());
                    let state = if crossing == "monitor" {
                        "Succeeded"
                    } else {
                        "Failed"
                    };
                    steps.push(clock.during(
                        on("GET /operations/x", ok(json!({"status": state}))),
                        DEADLINE,
                    ));
                    v1(format!("async:{base}/operations/x resource:{id}"))
                }
                "location" | "location_failure" => {
                    steps.push(token());
                    let response = if crossing == "location" {
                        status(204)
                    } else {
                        arm_error(409, "Conflict")
                    };
                    steps.push(clock.during(on("GET /operations/x", response), DEADLINE));
                    v1(format!("location:{base}/operations/x resource:{id}"))
                }
                "fallback" => {
                    steps.push(token());
                    steps.push(clock.during(on("GET /operations/x", status(404)), DEADLINE));
                    v1(format!("location:{base}/operations/x absent:{id}"))
                }
                "resource" | "resource_failure" => {
                    steps.push(token());
                    let mut resource = found(IMAGE, Some(OWNER));
                    if crossing == "resource_failure" {
                        resource["properties"]["provisioningState"] = json!("Failed");
                    }
                    steps.push(clock.during(on(line("GET", &id), ok(resource)), DEADLINE));
                    v1(format!("resource:{id}"))
                }
                "inventory" => {
                    steps.push(token());
                    steps.push(on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))));
                    let next = format!("{base}{id}/revisions?api-version={API_VERSION}&page=2");
                    steps.push(clock.during(
                        on(
                            line("GET", &format!("{id}/revisions")),
                            page(vec![entry("app-1--r1", false, 0, IMAGE)], Some(&next)),
                        ),
                        DEADLINE,
                    ));
                    v1(format!("stop:{id}"))
                }
                _ => unreachable!(),
            };
            let fake = serve(listener, steps);
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown), "{crossing}");
            fake.finish();
        }
    }

    #[test]
    fn poll_clock_failure_or_invalid_time_is_unknown_not_a_fresh_budget() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let mut arm = adapter(&base, mapped(&id), None);
        let clock = TestClock::install(&mut arm, START);
        let handle = v1(format!("stop-failed:{id}@Conflict"));
        assert_eq!(arm.poll(&handle), Ok(Poll::Failed("Conflict".into())));
        clock.set(START - 1);
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        *clock.sample.lock().unwrap() = None;
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        // A new call is refused before the clock is even read.
        for (verb, code) in [
            (update(), "update_fence_unproven"),
            (Verb::Delete, "delete_fence_unproven"),
            (Verb::Stop, "stop_fence_unproven"),
        ] {
            assert_eq!(arm.begin(&call(&id, verb)), Err(refused(code)));
        }
        let mut fresh = adapter(&base, mapped(&id), None);
        TestClock::install(&mut fresh, START - 1);
        assert_eq!(fresh.poll(&handle), Err(ArmError::Unknown));
        for (start, deadline) in [
            (START, START - 1),
            (u64::MAX, u64::MAX),
            (START, DEADLINE + 1),
            (START, DEADLINE - 1),
        ] {
            let mut metadata = envelope(&handle);
            metadata["started"] = json!(start);
            metadata["deadline"] = json!(deadline);
            assert_eq!(
                fresh.poll(&format!("arm:1:{metadata}")),
                Err(ArmError::Unknown)
            );
        }
        // A live process cannot extend its budget by holding UTC fixed.
        let mut monotonic = adapter(&base, mapped(&id), None);
        let clock = TestClock::install(&mut monotonic, START);
        assert_eq!(monotonic.poll(&handle), Ok(Poll::Failed("Conflict".into())));
        clock.sample.lock().unwrap().as_mut().unwrap().1 += Duration::from_millis(POLL_BUDGET_MS);
        assert_eq!(monotonic.poll(&handle), Err(ArmError::Unknown));
        assert!(fake.finish().is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn arm_observation_counts_kernel_suspend_even_with_utc_held_fixed() {
        use freshness_clock::fake;

        let (listener, base) = bind();
        let server = serve(listener, vec![]);
        let id = app("app-1");
        let mut arm = adapter(&base, mapped(&id), None);
        fake::boot();
        arm.clock.source = Box::new(|| Some((START, fake::now()?)));
        let handle = v1(format!("stop-failed:{id}@Conflict"));
        assert_eq!(arm.poll(&handle), Ok(Poll::Failed("Conflict".into())));
        fake::suspend(POLL_BUDGET_MS - 1);
        assert_eq!(arm.poll(&handle), Ok(Poll::Failed("Conflict".into())));
        fake::suspend(1);
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        fake::boot();
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        fake::break_clock();
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        assert!(server.finish().is_empty());
    }

    #[test]
    fn an_untimed_legacy_handle_requires_operator_reconciliation() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        for op in all_operations(&base, &id) {
            assert!(arm.decode(&op).is_some());
            assert_eq!(arm.poll(&op), Err(ArmError::Unknown));
        }
        legacy_handles_decode_without_rewriting_the_journal();
        assert!(fake.finish().is_empty());
    }

    const TENANT: &str = "0123456789abcdef0123456789abcdef";
    const CONTROL: &str = "control/state.json";
    const ATTEMPT: &str = "worker-a";

    struct Destructive {
        memory: Arc<Memory>,
        objects: Objects,
        ops: Operations,
        intent: Intent,
        guards: Guards,
        stop: bool,
    }

    /// Stage retirement's guard and route removal, stopping before cloud dispatch.
    struct UnavailableResource;

    impl Arm for UnavailableResource {
        /// Never: it dispatches nothing.
        fn dispatches_new_creates(&self) -> bool {
            false
        }

        /// Never: it dispatches nothing.
        fn dispatches_new_updates(&self) -> bool {
            false
        }

        /// Never: it dispatches nothing.
        fn dispatches_new_deletes(&self) -> bool {
            false
        }

        /// Models a stop-capable adapter (so retirement's pre-removal stop
        /// admission does not read) whose reads all fail: retirement holds
        /// the guard, removes the route, then stops at the stop's pre-read
        /// with nothing recorded or dispatched.
        fn dispatches_new_stops(&self) -> bool {
            true
        }

        fn begin(&self, _: &Call) -> Result<String, ArmError> {
            panic!("an unavailable resource must never be dispatched");
        }

        fn poll(&self, _: &str) -> Result<Poll, ArmError> {
            panic!("an unavailable resource has no handle");
        }

        fn read(&self, _: &str) -> Result<Option<Observed>, ArmError> {
            Err(ArmError::Unknown)
        }
    }

    impl Destructive {
        fn new(stop: bool, arm: &dyn Arm) -> Self {
            let (credentials, _) =
                credentials::tests::issued(&[("aaaaaaaaaaaa", Some(TENANT))], 0x77);
            let tenants = tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)]);
            let memory = Arc::new(Memory::default());
            let objects = Objects::new(memory.clone(), CONTROL);
            objects
                .create(
                    Snapshot::import(&credentials, Some(&tenants)).unwrap(),
                    START,
                )
                .unwrap();
            let ops = Operations::new(memory.clone(), "operations");
            let profile = json!({"resources": [{
                "id": app("app-1"),
                "ownership": "owned",
                "body": desired(&format!("example.azurecr.io/vlite@sha256:{}", "0".repeat(64))),
            }]})
            .to_string()
            .into_bytes();
            let payload = Payload::Create {
                name: "contoso".into(),
                max_vectors: Some(1000),
                writer_profile: sha256_hex(&profile),
                initialization: sha256_hex(b"init"),
                resources: vec![app("app-1")],
                secret_versions: vec!["archive-sas@3".into()],
                archive_target: None,
            };
            let mut intent = ops
                .accept(
                    "admin",
                    "create",
                    &payload,
                    &[profile, b"init".to_vec()],
                    START,
                )
                .unwrap()
                .intent;
            intent.tenant_id = TENANT.into();
            reserve(&ops, &objects, &intent, START).unwrap();
            ops.claim(&intent.operation_id, ATTEMPT, None).unwrap();
            let created = Action {
                resource: app("app-1"),
                operation: "create-app".into(),
                request_digest: sha256_hex(b"created"),
                destructive: false,
            };
            let Decision::Dispatch(sequence) =
                ops.record(&intent.operation_id, ATTEMPT, &created).unwrap()
            else {
                panic!("new create was not recorded");
            };
            ops.settle(&intent.operation_id, ATTEMPT, sequence, "created")
                .unwrap();
            let guards = Guards::new(memory.clone(), "target/");
            if stop {
                let route = Route {
                    reader: None,
                    ..Route::dedicated_for_test(TENANT, 1)
                };
                let receipt =
                    activate(&ops, &objects, &intent, &route, &sha256_hex(b"plan"), START).unwrap();
                ops.release(&objects, &intent, START).unwrap();
                intent = ops
                    .accept(
                        "admin",
                        "retire",
                        &Payload::Retire {
                            tenant_id: TENANT.into(),
                            expected_receipt: admin::receipt_digest(&receipt),
                            reason: "offboarded".into(),
                            data_disposition: DataDisposition::Retain,
                        },
                        &[],
                        START,
                    )
                    .unwrap()
                    .intent;
                Driver::new(&ops, arm, &intent, ATTEMPT, None, 1)
                    .unwrap()
                    .reserve_retirement(&objects, START)
                    .unwrap();
                assert_eq!(
                    Driver::new(&ops, &UnavailableResource, &intent, ATTEMPT, None, 1)
                        .unwrap()
                        .retire(&objects, &guards, START)
                        .err()
                        .unwrap()
                        .code,
                    "cloud_outcome_unknown"
                );
            } else {
                request_cancel(&ops, &objects, &intent, START).unwrap();
            }
            Self {
                memory,
                objects,
                ops,
                intent,
                guards,
                stop,
            }
        }

        fn owner(&self) -> String {
            format!("vlite-tenant:{TENANT}")
        }

        fn handle(&self, op: &str) -> String {
            let mut metadata = envelope(&v1(op));
            metadata["owner"] = json!(self.owner());
            format!("arm:1:{metadata}")
        }

        fn seed(&self, handle: Option<&str>) -> u64 {
            let operation = if self.stop { "stop-app" } else { "delete-app" };
            let id = app("app-1");
            let action = Action {
                resource: id.clone(),
                operation: operation.into(),
                request_digest: sha256_hex(
                    format!("{}\0{id}\0{operation}\0", self.owner()).as_bytes(),
                ),
                destructive: true,
            };
            let sequence = match self
                .ops
                .record(&self.intent.operation_id, ATTEMPT, &action)
                .unwrap()
            {
                Decision::Dispatch(sequence) | Decision::Reconcile(sequence) => sequence,
                Decision::Settled(_) => panic!("destructive action is already settled"),
            };
            if let Some(handle) = handle {
                self.ops
                    .observe(&self.intent.operation_id, ATTEMPT, sequence, handle)
                    .unwrap();
            }
            sequence
        }

        fn run(
            &self,
            arm: &dyn Arm,
            attempt: &str,
            prior: Option<&ActuatorStopped>,
        ) -> Result<(), ApiError> {
            let driver = Driver::new(&self.ops, arm, &self.intent, attempt, prior, 1)?;
            if self.stop {
                driver
                    .retire(&self.objects, &self.guards, START)
                    .map(|_| ())
            } else {
                driver.cleanup(&self.objects, &self.guards)
            }
        }

        fn assert_open(&self, sequence: u64, handle: Option<&str>, attempt: &str) {
            let journal = self.ops.journal(&self.intent.operation_id).unwrap();
            let step = journal
                .steps
                .iter()
                .find(|step| step.sequence == sequence)
                .unwrap();
            assert_eq!(step.outcome, StepOutcome::Uncertain {});
            assert_eq!(step.arm_operation.as_deref(), handle);
            assert_eq!(journal.attempt.as_deref(), Some(attempt));
            assert!(!journal.closed);
            assert!(
                self.ops
                    .terminal(&self.intent.operation_id)
                    .unwrap()
                    .is_none()
            );
            assert!(
                self.ops
                    .release(&self.objects, &self.intent, START)
                    .is_err()
            );
            assert!(matches!(
                self.objects
                    .read()
                    .unwrap()
                    .0
                    .lifecycle(TENANT)
                    .unwrap()
                    .slot,
                Slot::Reserved { .. }
            ));
            assert!(self.objects.read().unwrap().0.record_for(TENANT).is_none());
        }
    }

    fn read_owned(id: &str, owner: &str, stop: bool, active: bool, replicas: u64) -> Vec<Step> {
        let mut steps = vec![on(line("GET", id), ok(found(IMAGE, Some(owner))))];
        if stop {
            steps.push(on(
                line("GET", &format!("{id}/revisions")),
                page(vec![entry("app-1--r1", active, replicas, IMAGE)], None),
            ));
        }
        steps
    }

    fn blocked_destructive(expired: bool) {
        for stop in [false, true] {
            let (listener, base) = bind();
            let id = app("app-1");
            let mut arm = adapter(&base, mapped(&id), None);
            let fixture = Destructive::new(stop, &arm);
            let op = format!("{}{}", if stop { STOP } else { ABSENT }, id);
            let handle = fixture.handle(&op);
            let sequence = fixture.seed(Some(&handle));
            TestClock::install(&mut arm, if expired { DEADLINE } else { START });
            let owner = if expired {
                fixture.owner()
            } else {
                "vlite-tenant:foreign".into()
            };
            let mut steps = vec![token()];
            for _ in 0..2 {
                if !expired {
                    steps.push(on(line("GET", &id), ok(found(IMAGE, Some(&owner)))));
                }
                steps.extend(read_owned(&id, &owner, true, false, 0));
            }
            let fake = serve(listener, steps);
            for _ in 0..2 {
                let error = fixture.run(&arm, ATTEMPT, None).unwrap_err();
                assert_eq!(
                    error.code,
                    if expired {
                        "cloud_outcome_unknown"
                    } else {
                        "resource_ownership_conflict"
                    }
                );
                fixture.assert_open(sequence, Some(&handle), ATTEMPT);
            }
            let control = fixture.memory.raw(CONTROL).unwrap();
            assert!(Driver::new(&fixture.ops, &arm, &fixture.intent, "unfenced", None, 1).is_err());
            assert_eq!(fixture.memory.raw(CONTROL).unwrap(), control);
            assert!(
                fake.finish()
                    .iter()
                    .all(|request| request.line.starts_with("GET "))
            );
        }
    }

    #[test]
    fn a_deadline_leaves_the_driver_step_uncertain_and_the_claim_held() {
        blocked_destructive(true);
    }

    #[test]
    fn an_expired_or_foreign_destructive_handle_cannot_release_the_operation() {
        blocked_destructive(true);
        blocked_destructive(false);
    }

    #[test]
    fn ambiguous_or_incomplete_status_cannot_reconcile_an_old_mutation() {
        for body in [
            r#"{"status":"Running","status":"Succeeded"}"#,
            r#"{"status":"Succeeded","status":"Running"}"#,
            r#"{"status":"Succeeded","error":{"code":"Conflict","code":"Other"}}"#,
            r#"{"state":"Succeeded"}"#,
            r#"{"status":null}"#,
        ] {
            let (listener, base) = bind();
            let id = app("app-1");
            let arm = adapter(&base, mapped(&id), None);
            let fixture = Destructive::new(false, &arm);
            let handle = fixture.handle(&format!("async:{base}/operations/old absent:{id}"));
            let sequence = fixture.seed(Some(&handle));
            let fake = serve(
                listener,
                vec![
                    token(),
                    on("GET /operations/old", reply(200, &[], body)),
                    on(line("GET", &id), status(404)),
                ],
            );

            assert_eq!(
                fixture.run(&arm, ATTEMPT, None).unwrap_err().code,
                "cloud_outcome_unknown",
                "{body}"
            );
            fixture.assert_open(sequence, Some(&handle), ATTEMPT);
            assert_eq!(
                fixture.run(&arm, "successor", None).unwrap_err().code,
                "actuator_fence_unproven"
            );
            fixture.assert_open(sequence, Some(&handle), ATTEMPT);
            assert!(
                fake.finish()
                    .iter()
                    .all(|request| request.line.starts_with("GET "))
            );
        }
    }

    #[test]
    fn a_misbound_readback_cannot_reconcile_an_old_stop_or_release_its_guard() {
        for returned_id in [Value::Null, json!(app("other-app"))] {
            let (listener, base) = bind();
            let id = app("app-1");
            let arm = adapter(&base, mapped(&id), None);
            let fixture = Destructive::new(true, &arm);
            let handle = fixture.handle(&format!("stop:{id}"));
            let sequence = fixture.seed(Some(&handle));
            let mut resource = found(IMAGE, Some(&fixture.owner()));
            if returned_id.is_null() {
                resource.as_object_mut().unwrap().remove("id");
            } else {
                resource["id"] = returned_id;
            }
            let fake = serve(
                listener,
                vec![
                    token(),
                    on(line("GET", &id), ok(resource.clone())),
                    on(line("GET", &id), ok(resource)),
                ],
            );

            assert_eq!(
                fixture.run(&arm, ATTEMPT, None).unwrap_err().code,
                "cloud_outcome_unknown"
            );
            fixture.assert_open(sequence, Some(&handle), ATTEMPT);
            assert_eq!(
                fixture.guards.check_transfer(),
                Err(super::super::guard::Refusal::Reserved)
            );
            assert_eq!(
                fixture.run(&arm, "successor", None).unwrap_err().code,
                "actuator_fence_unproven"
            );
            fixture.assert_open(sequence, Some(&handle), ATTEMPT);
            assert!(
                fake.finish()
                    .iter()
                    .all(|request| request.line.starts_with("GET "))
            );
        }
    }

    #[test]
    fn resource_readbacks_require_a_unique_matching_id_before_observation() {
        let (listener, base) = bind();
        let id = app("app-1");
        let valid = found(IMAGE, Some(OWNER));
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("id");
        let mut foreign = valid.clone();
        foreign["id"] = json!(app("other-app"));
        let mut null = valid.clone();
        null["id"] = Value::Null;
        let mut recased = valid.clone();
        recased["id"] = json!(id.to_ascii_uppercase());
        let duplicate = format!(
            r#"{{"id":"{}",{}"#,
            app("other-app"),
            &valid.to_string()[1..]
        );
        let invalid = [
            missing.to_string(),
            foreign.to_string(),
            null.to_string(),
            duplicate,
        ];
        let mut steps = vec![token()];
        for body in &invalid {
            steps.push(on(line("GET", &id), reply(200, &[], body)));
            steps.push(on(line("GET", &id), reply(200, &[], body)));
        }
        steps.push(on(line("GET", &id), ok(recased)));
        let fake = serve(listener, steps);
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("resource:{id}"));
        for _ in invalid {
            assert_eq!(arm.read(&id), Err(ArmError::Unknown));
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        }
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        fake.finish();
    }

    fn no_handle_requires_reconciliation(stop: bool) {
        let (listener, base) = bind();
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let fixture = Destructive::new(stop, &arm);
        let sequence = fixture.seed(None);
        let mut steps = vec![token()];
        for phase in 0..3 {
            if stop {
                if phase == 2 {
                    let mut uncounted = entry("app-1--r1", false, 0, IMAGE);
                    uncounted["properties"]
                        .as_object_mut()
                        .unwrap()
                        .remove("replicas");
                    steps.push(on(
                        line("GET", &id),
                        ok(found(IMAGE, Some(&fixture.owner()))),
                    ));
                    steps.push(on(
                        line("GET", &format!("{id}/revisions")),
                        page(vec![uncounted], None),
                    ));
                } else {
                    steps.extend(read_owned(&id, &fixture.owner(), true, false, 0));
                }
            } else {
                steps.push(on(line("GET", &id), status(404)));
            }
        }
        let fake = serve(listener, steps);
        for _ in 0..2 {
            assert_eq!(
                fixture.run(&arm, ATTEMPT, None).unwrap_err().code,
                "cloud_outcome_unknown"
            );
            fixture.assert_open(sequence, None, ATTEMPT);
        }
        let proof = ActuatorStopped::proven_for_test(ATTEMPT, 1);
        assert_eq!(
            fixture
                .run(&arm, "worker-b", Some(&proof))
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        fixture.assert_open(sequence, None, "worker-b");
        assert!(
            fake.finish()
                .iter()
                .all(|request| request.line.starts_with("GET "))
        );
    }

    #[test]
    fn an_uncertain_delete_without_a_handle_requires_operator_reconciliation() {
        no_handle_requires_reconciliation(false);
    }

    #[test]
    fn an_uncertain_stop_without_a_handle_requires_operator_reconciliation() {
        no_handle_requires_reconciliation(true);
    }

    #[test]
    fn an_uncertain_delete_resumes_by_readback_without_a_second_delete() {
        let (listener, base) = bind();
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let fixture = Destructive::new(false, &arm);
        let sequence = fixture.seed(None);
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(found(IMAGE, Some(&fixture.owner())))),
                on(line("GET", &id), ok(found(IMAGE, Some(&fixture.owner())))),
                on(
                    line("GET", &format!("{id}/revisions")),
                    page(vec![entry("app-1--r1", false, 0, IMAGE)], None),
                ),
                on(line("GET", &id), status(404)),
                on(line("GET", &id), status(404)),
            ],
        );
        // A delete handle persisted before new deletes were refused.
        let handle = fixture.handle(&format!("{ABSENT}{id}"));
        fixture
            .ops
            .observe(&fixture.intent.operation_id, ATTEMPT, sequence, &handle)
            .unwrap();
        let restarted = adapter(&base, mapped(&id), None);
        assert_eq!(
            fixture.run(&restarted, ATTEMPT, None).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        fixture.assert_open(sequence, Some(&handle), ATTEMPT);
        fixture.run(&restarted, ATTEMPT, None).unwrap();
        let journal = fixture.ops.journal(&fixture.intent.operation_id).unwrap();
        assert_eq!(
            journal.steps.last().unwrap().outcome,
            StepOutcome::Settled {
                observed: "deleted".into()
            }
        );
        assert_eq!(
            journal.steps.last().unwrap().arm_operation.as_deref(),
            Some(handle.as_str())
        );
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    #[test]
    fn an_uncertain_stop_resumes_without_redeactivating_any_revision() {
        let (listener, base) = bind();
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let fixture = Destructive::new(true, &arm);
        let sequence = fixture.seed(None);
        let mut steps = vec![token()];
        for _ in 0..2 {
            // A later active revision is observed, never deactivated on resume.
            steps.push(on(
                line("GET", &id),
                ok(found(IMAGE, Some(&fixture.owner()))),
            ));
            steps.push(on(
                line("GET", &format!("{id}/revisions")),
                page(
                    vec![
                        entry("app-1--r1", false, 1, IMAGE),
                        entry("app-1--later", true, 1, IMAGE),
                    ],
                    None,
                ),
            ));
        }
        for _ in 0..2 {
            steps.extend(read_owned(&id, &fixture.owner(), true, false, 0));
        }
        let fake = serve(listener, steps);
        // A stop handle persisted before new stops were refused.
        let handle = fixture.handle(&format!("{STOP}{id}"));
        fixture
            .ops
            .observe(&fixture.intent.operation_id, ATTEMPT, sequence, &handle)
            .unwrap();
        let restarted = adapter(&base, mapped(&id), None);
        assert_eq!(
            fixture.run(&restarted, ATTEMPT, None).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        fixture.assert_open(sequence, Some(&handle), ATTEMPT);
        fixture.run(&restarted, ATTEMPT, None).unwrap();
        let journal = fixture.ops.journal(&fixture.intent.operation_id).unwrap();
        assert_eq!(
            journal
                .steps
                .iter()
                .find(|s| s.sequence == sequence)
                .unwrap()
                .outcome,
            StepOutcome::Settled {
                observed: "stopped".into()
            }
        );
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    #[test]
    fn a_partial_stop_failure_is_not_replayed_or_reclassified_as_success() {
        let (listener, base) = bind();
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let fixture = Destructive::new(true, &arm);
        let sequence = fixture.seed(None);
        let mut steps = vec![token()];
        steps.extend(read_owned(&id, &fixture.owner(), true, false, 0));
        let fake = serve(listener, steps);
        // A partial stop persisted before new stops were refused.
        let handle = fixture.handle(&format!("{STOP_FAILED}{id}@Conflict"));
        fixture
            .ops
            .observe(&fixture.intent.operation_id, ATTEMPT, sequence, &handle)
            .unwrap();
        for _ in 0..2 {
            assert_eq!(
                fixture.run(&arm, ATTEMPT, None).unwrap_err().code,
                "cloud_action_failed"
            );
        }
        let journal = fixture.ops.journal(&fixture.intent.operation_id).unwrap();
        assert_eq!(
            journal
                .steps
                .iter()
                .find(|s| s.sequence == sequence)
                .unwrap()
                .outcome,
            StepOutcome::Settled {
                observed: "failed:Conflict".into()
            }
        );
        assert!(
            fixture
                .ops
                .release(&fixture.objects, &fixture.intent, START)
                .is_err()
        );
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    // ------------------------------------------------------------ begin

    /// Live `arm19a`: ACA ignores `If-None-Match: *` on an existing app, so
    /// no pre-read makes a PUT create-only. A new create is refused after
    /// the local checks and before any token or request, on every adapter.
    #[test]
    fn a_new_create_is_refused_before_any_token_or_request() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), Some(CLIENT_ID));
        for _ in 0..2 {
            assert_eq!(
                arm.begin(&call(&id, create())),
                Err(refused("create_primitive_unproven"))
            );
        }
        // Even an unpersistable handle or a failed clock refuses the same.
        let mut long = call(&id, create());
        long.owner.push_str(&"x".repeat(4096));
        assert_eq!(arm.begin(&long), Err(refused("create_primitive_unproven")));
        let mut stopped = adapter(&base, mapped(&id), None);
        *TestClock::install(&mut stopped, START)
            .sample
            .lock()
            .unwrap() = None;
        assert_eq!(
            stopped.begin(&call(&id, create())),
            Err(refused("create_primitive_unproven"))
        );
        // Local validation still runs first and keeps its own codes.
        let other = Verb::Put {
            config_digest: digest::config_digest(&desired("example.azurecr.io/other:2")),
        };
        assert_eq!(
            arm.begin(&call(&id, other)),
            Err(refused("config_digest_mismatch"))
        );
        assert_eq!(
            arm.begin(&call(&app("app-2"), create())),
            Err(refused("resource_unmapped"))
        );
        // The production adapter refuses the same, with nothing listening.
        let bodies = mapped(&id).into_iter().collect();
        let production = ArmClient::new(bodies, IdentitySource::Imds, None).unwrap();
        assert_eq!(
            production.begin(&call(&id, create())),
            Err(refused("create_primitive_unproven"))
        );
        assert!(fake.finish().is_empty());
    }

    /// Refusing new creates never strands one dispatched before: a persisted
    /// create handle (monitor or `resource:` readback) is still polled.
    #[test]
    fn persisted_create_handles_stay_pollable() {
        let (listener, base) = bind();
        let id = app("app-1");
        let path = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/providers/Microsoft.App/locations/westus2/containerappOperationStatuses/op-1?api-version={API_VERSION}"
        );
        let operation = format!("{base}{path}");
        let mut pending = found(IMAGE, Some(OWNER));
        pending["properties"]["provisioningState"] = json!("InProgress");
        let fake = serve(
            listener,
            vec![
                token(),
                on(format!("GET {path}"), ok(json!({"status": "InProgress"}))),
                on(format!("GET {path}"), ok(json!({"status": "Succeeded"}))),
                on("GET /operations/x", status(202)),
                on("GET /operations/x", status(204)),
                on(line("GET", &id), ok(pending)),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        assert_eq!(
            arm.begin(&call(&id, create())),
            Err(refused("create_primitive_unproven"))
        );
        let handle = v1(format!("async:{operation} resource:{id}"));
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        let located = v1(format!("location:{base}/operations/x resource:{id}"));
        assert_eq!(arm.poll(&located), Ok(Poll::Running));
        assert_eq!(arm.poll(&located), Ok(Poll::Succeeded));
        let resource = v1(format!("resource:{id}"));
        assert_eq!(arm.poll(&resource), Ok(Poll::Running));
        assert_eq!(arm.poll(&resource), Ok(Poll::Succeeded));
        // An unknown-outcome create whose app is not there stays unknown.
        assert_eq!(arm.poll(&resource), Err(ArmError::Unknown));
        let seen = fake.finish();
        // The token is for Resource Manager, from the platform endpoint.
        assert_eq!(
            seen[0].line.to_ascii_lowercase(),
            "get /msi/token?api-version=2019-08-01&resource=https%3a%2f%2fmanagement.azure.com%2f"
        );
        assert_eq!(seen[0].header("x-identity-header"), Some("hdr-secret"));
        assert_eq!(seen[0].header("authorization"), None);
        for request in &seen[1..] {
            assert_eq!(request.header("authorization"), Some("Bearer arm-token"));
        }
    }

    /// EPIC-008 ITEM-020: ACA ignores `If-None-Match` and no ETag/`If-Match`
    /// is proven, so nothing server-side fences the pre-read owner check to
    /// a PUT: a replacement in between would be overwritten and tagged ours,
    /// and readback would then accept it. A new update is refused after the
    /// local checks and before any token or request.
    #[test]
    fn a_new_update_is_refused_before_any_token_or_request() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), Some(CLIENT_ID));
        assert!(!arm.dispatches_new_updates());
        assert_eq!(
            arm.begin(&call(&id, update())),
            Err(refused("update_fence_unproven"))
        );
        assert!(fake.finish().is_empty());
    }

    /// EPIC-008 ITEM-011/020: nothing proven server-side binds the
    /// owner-check GET to a DELETE or to the revision deactivations (the
    /// ACA REST references document no conditional header for either), so
    /// a replacement in between would be deleted or stopped. A new delete
    /// or stop is refused after the local checks (whose codes come first)
    /// and before any token or request, mapped or stop-only.
    #[test]
    fn a_new_delete_or_stop_is_refused_before_any_token_or_request() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let only = app("reader-1");
        let mut arm = adapter(&base, mapped(&id), Some(CLIENT_ID));
        arm = arm.with_stop_only(vec![only.clone()]).unwrap();
        assert!(!arm.dispatches_new_deletes());
        assert!(!arm.dispatches_new_stops());
        for _ in 0..2 {
            assert_eq!(
                arm.begin(&call(&id, Verb::Delete)),
                Err(refused("delete_fence_unproven"))
            );
            assert_eq!(
                arm.begin(&call(&id, Verb::Stop)),
                Err(refused("stop_fence_unproven"))
            );
            assert_eq!(
                arm.begin(&call(&only, Verb::Stop)),
                Err(refused("stop_fence_unproven"))
            );
        }
        // Local validation still runs first and keeps its own codes.
        assert_eq!(
            arm.begin(&call(&only, Verb::Delete)),
            Err(refused("resource_unmapped"))
        );
        assert_eq!(
            arm.begin(&call(&app("app-2"), Verb::Stop)),
            Err(refused("resource_unmapped"))
        );
        // Even an unpersistable owner or a failed clock refuses the same.
        let mut long = call(&id, Verb::Delete);
        long.owner.push_str(&"x".repeat(4096));
        assert_eq!(arm.begin(&long), Err(refused("delete_fence_unproven")));
        let mut stopped = adapter(&base, mapped(&id), None);
        *TestClock::install(&mut stopped, START)
            .sample
            .lock()
            .unwrap() = None;
        assert_eq!(
            stopped.begin(&call(&id, Verb::Stop)),
            Err(refused("stop_fence_unproven"))
        );
        // The production adapter refuses the same, with nothing listening.
        let bodies = mapped(&id).into_iter().collect();
        let production = ArmClient::new(bodies, IdentitySource::Imds, None).unwrap();
        assert!(!production.dispatches_new_deletes() && !production.dispatches_new_stops());
        for (verb, code) in [
            (Verb::Delete, "delete_fence_unproven"),
            (Verb::Stop, "stop_fence_unproven"),
        ] {
            assert_eq!(production.begin(&call(&id, verb)), Err(refused(code)));
        }
        assert!(fake.finish().is_empty());
    }

    /// An update handle persisted before updates were refused still follows
    /// its async operation (never redispatched).
    #[test]
    fn a_persisted_update_handle_still_follows_its_async_operation() {
        let (listener, base) = bind();
        let id = app("app-1");
        let digest = digest::config_digest(&desired(IMAGE));
        let path = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/providers/Microsoft.App/locations/westus2/containerappOperationStatuses/op-1?api-version={API_VERSION}"
        );
        let operation = format!("{base}{path}");
        let fake = serve(
            listener,
            vec![
                token(),
                on(format!("GET {path}"), ok(json!({"status": "InProgress"}))),
                on(format!("GET {path}"), ok(json!({"status": "Succeeded"}))),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        assert_eq!(
            arm.begin(&call(&id, update())),
            Err(refused("update_fence_unproven"))
        );
        let handle = v1(format!("async:{operation} update:{id}@{digest}"));
        assert!(text(&handle));
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        let seen = fake.finish();
        // The token is for Resource Manager, from the platform endpoint.
        assert_eq!(
            seen[0].line.to_ascii_lowercase(),
            "get /msi/token?api-version=2019-08-01&resource=https%3a%2f%2fmanagement.azure.com%2f"
        );
        assert_eq!(seen[0].header("x-identity-header"), Some("hdr-secret"));
        assert_eq!(seen[0].header("authorization"), None);
        for request in &seen[1..] {
            assert_eq!(
                request.header("authorization"),
                Some("Bearer arm-token"),
                "{}",
                request.line
            );
            assert!(
                request.line.contains("api-version=2026-07-01"),
                "{}",
                request.line
            );
        }
        assert_eq!(seen.len(), 3);
        // The operation is only read: nothing is sent to the app.
        assert!(seen[1..].iter().all(|request| !request.line.contains(&id)));
    }

    #[test]
    fn local_checks_refuse_before_any_request() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let storage = format!("{env}/storages/share-1");
        let singletons = [
            app("vlite-app"),
            format!("{SCOPE}/managedEnvironments/VLITE-ENV"),
            format!("{env}/storages/vlite-data"),
        ];
        let mut bodies = mapped(&id);
        for other in singletons.iter().chain([&env, &storage]) {
            bodies.push((other.clone(), desired(IMAGE)));
        }
        let arm = adapter(&base, bodies, None);
        let invalid = [
            String::new(),
            "app-1".into(),
            format!("{id}/revisions"),
            format!("{id}?x=1"),
            format!("{SCOPE}/containerApps/a/../app-1"),
            id.replace("Microsoft.App", "Microsoft.Web"),
            id.replace("app-1", "App-1"),
        ];
        for verb in [create(), update(), Verb::Delete, Verb::Stop] {
            let begin = |id: &str| arm.begin(&call(id, verb.clone()));
            for id in &singletons {
                assert_eq!(begin(id), Err(refused("singleton_refused")), "{id}");
            }
            assert_eq!(begin(&env), Err(refused("resource_type_unsupported")));
            assert_eq!(begin(&storage), Err(refused("resource_type_unsupported")));
            assert_eq!(begin(&app("app-2")), Err(refused("resource_unmapped")));
            for id in &invalid {
                assert_eq!(begin(id), Err(refused("resource_id_invalid")), "{id}");
            }
        }
        // A write sends exactly the mapped body the driver asked for.
        let other = digest::config_digest(&desired("example.azurecr.io/other:2"));
        let put = Verb::Put {
            config_digest: other.clone(),
        };
        let update = Verb::Update {
            config_digest: other,
        };
        for verb in [put, update] {
            assert_eq!(
                arm.begin(&call(&id, verb)),
                Err(refused("config_digest_mismatch"))
            );
        }
        let tagged = |tags: Value| {
            let mut body = desired(IMAGE);
            body["tags"] = tags;
            body
        };
        for (body, code) in [
            (tagged(json!({"VLITE-TENANT": OWNER})), "owner_tag_reserved"),
            (
                tagged(json!({"team": "data", "Vlite-Tenant": "x"})),
                "owner_tag_reserved",
            ),
            (tagged(Value::Null), "body_invalid"),
            (tagged(json!("team")), "body_invalid"),
            (tagged(json!([])), "body_invalid"),
            (json!(["not", "an", "object"]), "body_invalid"),
        ] {
            let arm = adapter(&base, vec![(id.clone(), body.clone())], None);
            let config_digest = digest::config_digest(&body);
            let put = Verb::Put {
                config_digest: config_digest.clone(),
            };
            assert_eq!(arm.begin(&call(&id, put)), Err(refused(code)), "{body}");
            let update = Verb::Update { config_digest };
            assert_eq!(arm.begin(&call(&id, update)), Err(refused(code)), "{body}");
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn monitor_urls_off_the_base_are_never_called() {
        let (elsewhere, other) = bind();
        let other_fake = serve(elsewhere, vec![]);
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let host = base.trim_start_matches("http://");
        let foreign = format!("{other}/operations/op-1?api-version={API_VERSION}");
        let userinfo = format!("http://user:secret@{host}/operations/op-1");
        let https = format!("https://{host}/operations/op-1");
        let arm = adapter(&base, mapped(&id), None);
        // Persisted handles off the base stay unknown and are never called.
        for handle in [
            format!("async:{foreign} resource:{id}"),
            format!("location:{foreign} resource:{id}"),
            format!("async:{userinfo} resource:{id}"),
            format!("location:{https} resource:{id}"),
            format!("location:{foreign} absent:{id}"),
            format!("async:{foreign} stop:{id}"),
        ] {
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown), "{handle}");
            assert_eq!(arm.poll(&v1(&handle)), Err(ArmError::Unknown), "{handle}");
        }
        assert!(fake.finish().is_empty());
        assert!(other_fake.finish().is_empty());
    }

    #[test]
    fn a_new_update_is_refused_whatever_the_live_app() {
        // The owner-check GET and the PUT were never fenced together, so no
        // live state makes a new update dispatchable: nothing is requested.
        let (listener, base) = bind();
        let id = app("app-1");
        let fake = serve(listener, vec![]);
        // Profile IDs match ASCII case-insensitively.
        let bodies = vec![(id.to_ascii_uppercase(), desired(IMAGE))];
        let arm = adapter(&base, bodies, Some(CLIENT_ID));
        for _ in 0..3 {
            assert_eq!(
                arm.begin(&call(&id, update())),
                Err(refused("update_fence_unproven"))
            );
        }
        assert!(fake.finish().is_empty());
    }

    /// A delete handle persisted before new deletes were refused is still
    /// followed to an owned absence, by its monitor or by readback.
    #[test]
    fn a_persisted_delete_handle_watches_our_app_go() {
        let (listener, base) = bind();
        let id = app("app-1");
        let path = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/providers/Microsoft.App/locations/westus2/containerappOperationResults/op-3?api-version={API_VERSION}"
        );
        let located = format!("{base}{path}");
        let fake = serve(
            listener,
            vec![
                token(),
                on(format!("GET {path}"), status(202)),
                on(format!("GET {path}"), status(204)),
                on(line("GET", &id), status(404)),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("location:{located} absent:{id}"));
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        // A completed monitor still needs the app gone.
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        let absent = v1(format!("absent:{id}"));
        assert_eq!(arm.poll(&absent), Ok(Poll::Running));
        assert_eq!(arm.poll(&absent), Ok(Poll::Succeeded));
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    /// A stop handle persisted before new stops were refused still waits
    /// until no revision is active (nor draining a replica).
    #[test]
    fn a_persisted_stop_handle_waits_for_no_active_revision() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(
                        vec![
                            entry("app-1--r1", false, 0, IMAGE),
                            entry("app-1--r2", false, 0, IMAGE),
                            entry("app-1--r3", false, 1, IMAGE),
                        ],
                        None,
                    ),
                ),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(vec![entry("app-1--r1", false, 0, IMAGE)], None),
                ),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let handle = v1(format!("stop:{id}"));
        // r3 is deactivated but still drains a replica.
        assert_eq!(arm.poll(&handle), Ok(Poll::Running));
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        // A deleted app has no active revision either.
        assert_eq!(arm.poll(&handle), Ok(Poll::Succeeded));
        let seen = fake.finish();
        assert!(
            seen.iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
        assert_eq!(seen[1].header("authorization"), Some("Bearer arm-token"));
    }

    /// ITEM-013 prerequisite (offline): an app listed stop-only has no
    /// profile body. It is never created, updated or deleted; a new stop is
    /// refused like a mapped app's (no ownership fence is proven), and a
    /// stop handle persisted for it earlier still polls. Nothing is sent
    /// but the poll's reads.
    #[test]
    fn a_stop_only_app_is_never_written_and_its_persisted_stop_still_polls() {
        let (listener, base) = bind();
        let id = app("app-2");
        let list = format!("{id}/revisions");
        let mut resource = found(IMAGE, Some(OWNER));
        resource["id"] = json!(id);
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(resource)),
                on(
                    line("GET", &list),
                    page(vec![entry("app-2--r1", false, 0, IMAGE)], None),
                ),
            ],
        );
        let arm = adapter(&base, mapped(&app("app-1")), None)
            .with_stop_only([id.clone()])
            .unwrap();
        for verb in [create(), update(), Verb::Delete] {
            assert_eq!(
                arm.begin(&call(&id, verb)),
                Err(refused("resource_unmapped"))
            );
        }
        // Stop-only is per ID: an unlisted app is still unmapped.
        assert_eq!(
            arm.begin(&call(&app("app-3"), Verb::Stop)),
            Err(refused("resource_unmapped"))
        );
        assert_eq!(
            arm.begin(&call(&id, Verb::Stop)),
            Err(refused("stop_fence_unproven"))
        );
        assert_eq!(arm.poll(&v1(format!("stop:{id}"))), Ok(Poll::Succeeded));
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    #[test]
    fn stop_only_ids_are_distinct_unmapped_non_singleton_container_apps() {
        let id = app("app-1");
        let client = || {
            let bodies = BTreeMap::from([(id.clone(), desired(IMAGE))]);
            ArmClient::for_test("http://127.0.0.1:9", bodies, IdentitySource::Imds, None).unwrap()
        };
        let refused_sets = [
            // Already mapped (exactly or in another case): one role per ID.
            vec![id.clone()],
            vec![id.to_ascii_uppercase()],
            vec![app("app-2"), app("app-2")],
            vec![app("vlite-app")],
            vec![format!("{SCOPE}/managedEnvironments/env-1")],
            vec!["app-2".to_owned()],
            vec![format!("{SCOPE}/containerApps/App-2")],
        ];
        for ids in refused_sets {
            let error = client().with_stop_only(ids.clone()).err().unwrap();
            assert_eq!(error.status.as_u16(), 422, "{ids:?}");
        }
        assert!(client().with_stop_only([app("app-2")]).is_ok());
        assert!(client().with_stop_only(Vec::new()).is_ok());
    }

    #[test]
    fn a_missing_replica_count_never_proves_a_stop() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(OWNER))));
        let listed = |items: Vec<Value>| on(line("GET", &list), page(items, None));
        // A revision whose live replica count ARM left out.
        let uncounted = |name: &str, active: bool| {
            let mut item = entry(name, active, 0, IMAGE);
            item["properties"]
                .as_object_mut()
                .unwrap()
                .remove("replicas");
            item
        };
        let fake = serve(
            listener,
            vec![
                token(),
                ours(),
                listed(vec![uncounted("app-1--r1", false)]),
                ours(),
                listed(vec![uncounted("app-1--r1", false)]),
                ours(),
                listed(vec![
                    entry("app-1--r2", true, 1, IMAGE),
                    uncounted("app-1--r1", false),
                ]),
                ours(),
                listed(vec![uncounted("app-1--r2", true)]),
                ours(),
                listed(vec![entry("app-1--r1", false, 1, IMAGE)]),
                ours(),
                listed(vec![entry("app-1--r1", false, 0, IMAGE)]),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let stop = v1(format!("stop:{id}"));
        // Deactivated, but whether it still drains replicas is unknown.
        assert_eq!(arm.poll(&stop), Err(ArmError::Unknown));
        assert_eq!(
            arm.read(&id).unwrap().unwrap().revisions,
            Revisions::Incomplete
        );
        // Never a complete inventory, flagged or not.
        for _ in 0..2 {
            assert_eq!(
                arm.read(&id).unwrap().unwrap().revisions,
                Revisions::Incomplete
            );
        }
        // Explicit counts, and a deleted app, still decide the same handle.
        assert_eq!(arm.poll(&stop), Ok(Poll::Running));
        assert_eq!(arm.poll(&stop), Ok(Poll::Succeeded));
        assert_eq!(arm.poll(&stop), Ok(Poll::Succeeded));
        fake.finish();
    }

    // ------------------------------------------------------------- read

    #[test]
    fn a_read_reports_owner_digest_state_and_every_revision() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let next = format!("{base}{list}?api-version={API_VERSION}&$skiptoken=page-2");
        let unmapped = app("app-2");
        let mut unmapped_resource = found(IMAGE, None);
        unmapped_resource["id"] = json!(unmapped);
        let mut pending = found(IMAGE, Some(OWNER));
        pending["properties"]["provisioningState"] = json!("InProgress");
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), status(404)),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(
                        vec![entry("app-1--r1", false, 0, "example.azurecr.io/vlite:0")],
                        Some(&next),
                    ),
                ),
                on(
                    format!("GET {list}?api-version={API_VERSION}&$skiptoken=page-2"),
                    page(vec![entry("app-1--r2", true, 1, IMAGE)], None),
                ),
                on(
                    line("GET", &id),
                    ok(found("example.azurecr.io/other:2", Some(OWNER))),
                ),
                on(line("GET", &list), page(vec![], None)),
                on(line("GET", &unmapped), ok(unmapped_resource)),
                on(
                    line("GET", &format!("{unmapped}/revisions")),
                    page(vec![entry("app-2--r1", true, 0, IMAGE)], None),
                ),
                on(line("GET", &id), ok(pending)),
                on(line("GET", &list), page(vec![], None)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let digest = digest::config_digest(&desired(IMAGE));
        assert_eq!(arm.read(&id), Ok(None));
        // ARM's echo, with its extra fields, matches the profile body.
        let observed = arm.read(&id).unwrap().unwrap();
        assert_eq!(observed.owner.as_deref(), Some(OWNER));
        assert_eq!(observed.config_digest, digest);
        assert!(observed.succeeded);
        assert_eq!(
            observed.revisions,
            Revisions::Complete(vec![
                Revision {
                    name: "app-1--r1".into(),
                    active: false,
                    config_digest: digest::config_digest(&desired("example.azurecr.io/vlite:0")),
                },
                Revision {
                    name: "app-1--r2".into(),
                    active: true,
                    config_digest: digest.clone(),
                },
            ])
        );
        // A differing desired field changes the digest.
        let observed = arm.read(&id).unwrap().unwrap();
        assert_ne!(observed.config_digest, digest);
        assert_eq!(observed.revisions, Revisions::Complete(vec![]));
        // An unmapped resource never matches anything.
        let observed = arm.read(&unmapped).unwrap().unwrap();
        assert_eq!(observed.owner, None);
        assert_eq!(observed.config_digest, "unmapped");
        assert_eq!(
            observed.revisions,
            Revisions::Complete(vec![Revision {
                name: "app-2--r1".into(),
                active: true,
                config_digest: "unmapped".into(),
            }])
        );
        // Not provisioned yet.
        let observed = arm.read(&id).unwrap().unwrap();
        assert!(!observed.succeeded);
        assert_eq!(observed.config_digest, digest);
        // An invalid ID is never requested.
        assert_eq!(arm.read("/subscriptions/x"), Err(ArmError::Unknown));
        assert_eq!(arm.read(&format!("{id}/revisions")), Err(ArmError::Unknown));
        fake.finish();
    }

    /// EPIC-005 ITEM-012 readback: a volume or mount the profile body does
    /// not state is outside the digest's projection, so the read reports
    /// separately whether the live resource or an active revision declares
    /// any (any key, any depth, any letter case, even an empty list).
    #[test]
    fn a_read_reports_actual_volumes_and_mounts_the_digest_cannot_see() {
        let (listener, base) = bind();
        let id = app("app-1");
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let list = format!("{id}/revisions");
        let with = |change: fn(&mut Value)| {
            let mut found = found(IMAGE, Some(OWNER));
            change(&mut found);
            ok(found)
        };
        let mounted = |name: &str, active: bool, replicas: u64| {
            let mut item = entry(name, active, replicas, IMAGE);
            item["properties"]["template"]["containers"][0]["volumeMounts"] =
                json!([{"volumeName": "data", "mountPath": "/data"}]);
            item
        };
        let active = || page(vec![entry("app-1--r1", true, 1, IMAGE)], None);
        let fake = serve(
            listener,
            vec![
                token(),
                // Out-of-band volume on the live app.
                on(
                    line("GET", &id),
                    with(|f| {
                        f["properties"]["template"]["volumes"] = json!([{"name": "data", "storageType": "AzureFile", "storageName": "vlite-data"}]);
                    }),
                ),
                on(line("GET", &list), active()),
                // An init container's mount, in another letter case.
                on(
                    line("GET", &id),
                    with(|f| {
                        f["properties"]["template"]["initContainers"] =
                            json!([{"name": "i", "VOLUMEMOUNTS": [{"volumeName": "x"}]}]);
                    }),
                ),
                on(line("GET", &list), active()),
                // Even an empty list.
                on(
                    line("GET", &id),
                    with(|f| f["properties"]["template"]["volumes"] = json!([])),
                ),
                on(line("GET", &list), active()),
                // A clean app whose active revision mounts.
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(vec![mounted("app-1--r2", true, 1)], None),
                ),
                // Deactivated but still running replicas: still active.
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(vec![mounted("app-1--r1", false, 1)], None),
                ),
                // An inactive revision without replicas serves nothing.
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(
                        vec![
                            mounted("app-1--r1", false, 0),
                            entry("app-1--r2", true, 1, IMAGE),
                        ],
                        None,
                    ),
                ),
                // A managed environment body is checked the same way.
                on(
                    line("GET", &env),
                    ok(
                        json!({"id": env, "properties": {"provisioningState": "Succeeded", "volumes": []}}),
                    ),
                ),
                on(
                    line("GET", &env),
                    ok(json!({"id": env, "properties": {"provisioningState": "Succeeded"}})),
                ),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let digest = digest::config_digest(&desired(IMAGE));
        for _ in 0..4 {
            let observed = arm.read(&id).unwrap().unwrap();
            // The subset digest alone would accept it.
            assert_eq!(observed.config_digest, digest);
            assert!(observed.mounts);
        }
        assert!(arm.read(&id).unwrap().unwrap().mounts);
        let observed = arm.read(&id).unwrap().unwrap();
        assert!(!observed.mounts);
        assert!(matches!(observed.revisions, Revisions::Complete(r) if r.len() == 2));
        assert!(arm.read(&env).unwrap().unwrap().mounts);
        assert!(!arm.read(&env).unwrap().unwrap().mounts);
        fake.finish();
    }

    /// `value` (an app body, its readback or a revision item) declaring the
    /// reader layout (`templates.ps1`'s before W-AUTH, batch 74) at secret
    /// generation `g`.
    fn delivered(mut value: Value, g: u32) -> Value {
        let template = &mut value["properties"]["template"];
        template["volumes"] = json!([
            {"name": "vlite-config", "storageType": "Secret", "secrets": [
                {"secretRef": format!("archive-target-g{g}"), "path": "archive-target.json"},
                {"secretRef": format!("backend-trust-g{g}"), "path": "trust.json"},
                {"secretRef": format!("control-target-g{g}"), "path": "control-target.json"},
                {"secretRef": format!("reader-config-g{g}"), "path": "reader.json"},
                {"secretRef": format!("verify-g{g}"), "path": "public-keys.json"}
            ]},
            {"name": "vlite-data", "storageType": "EmptyDir"}
        ]);
        template["containers"][0]["volumeMounts"] = json!([
            {"volumeName": "vlite-config", "mountPath": "/run/vlite"},
            {"volumeName": "vlite-data", "mountPath": "/data"}
        ]);
        value
    }

    /// The reader delivery slice: storage the desired body declares exactly
    /// (live and on every active revision) is not drift; anything else,
    /// including a missing declaration, is.
    #[test]
    fn a_read_reports_storage_that_differs_from_the_desired_declarations() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let live = |g: u32, change: fn(&mut Value)| {
            // Exactly the desired generation's secrets: storage alone varies.
            let mut found = materialized(delivered(found(IMAGE, Some(OWNER)), g), 3, None);
            change(&mut found);
            ok(found)
        };
        let revision = |name: &str, active: bool, replicas: u64, g: Option<u32>| {
            let item = entry(name, active, replicas, IMAGE);
            g.map_or(item.clone(), |g| delivered(item, g))
        };
        let same = |_: &mut Value| {};
        let current = || page(vec![revision("app-1--r1", true, 1, Some(3))], None);
        let fake = serve(
            listener,
            vec![
                token(),
                // Exactly as declared, live and on the active revision.
                on(line("GET", &id), live(3, same)),
                on(line("GET", &list), current()),
                // ARM's null members are not declarations.
                on(
                    line("GET", &id),
                    live(3, |f| {
                        f["properties"]["template"]["volumes"][1]["mountOptions"] = json!(null)
                    }),
                ),
                on(line("GET", &list), current()),
                // An inactive zero-replica revision serves nothing.
                on(line("GET", &id), live(3, same)),
                on(
                    line("GET", &list),
                    page(
                        vec![
                            revision("app-1--r0", false, 0, None),
                            revision("app-1--r1", true, 1, Some(3)),
                        ],
                        None,
                    ),
                ),
                // Another secret generation live.
                on(line("GET", &id), live(4, same)),
                on(line("GET", &list), current()),
                // An extra out-of-band volume live.
                on(
                    line("GET", &id),
                    live(3, |f| {
                        f["properties"]["template"]["volumes"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"name": "w", "storageType": "AzureFile", "storageName": "vlite-data"}));
                    }),
                ),
                on(line("GET", &list), current()),
                // An init container's mount, in another letter case.
                on(
                    line("GET", &id),
                    live(3, |f| {
                        f["properties"]["template"]["initContainers"] =
                            json!([{"name": "i", "VOLUMEMOUNTS": [{"volumeName": "vlite-data"}]}]);
                    }),
                ),
                on(line("GET", &list), current()),
                // The live app lost its declarations.
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &list), current()),
                // An active revision without them, or of another generation.
                on(line("GET", &id), live(3, same)),
                on(
                    line("GET", &list),
                    page(vec![revision("app-1--r2", true, 1, None)], None),
                ),
                on(line("GET", &id), live(3, same)),
                on(
                    line("GET", &list),
                    page(vec![revision("app-1--r2", true, 1, Some(2))], None),
                ),
            ],
        );
        let arm = adapter(
            &base,
            vec![(id.clone(), delivered(desired(IMAGE), 3))],
            None,
        );
        for _ in 0..3 {
            let observed = arm.read(&id).unwrap().unwrap();
            assert!(!observed.mounts);
            assert!(matches!(observed.revisions, Revisions::Complete(_)));
        }
        for _ in 0..6 {
            assert!(arm.read(&id).unwrap().unwrap().mounts);
        }
        fake.finish();
    }

    /// ha-reader-identity-contract: the subset digest cannot see a managed
    /// identity added out of band, so a desired body stating its identity
    /// is compared whole on the live read: exactly its type and its set of
    /// user-assigned identities (ARM's echoed IDs ignored), else drift.
    #[test]
    fn a_read_reports_a_managed_identity_other_than_the_desired_one() {
        const MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader";
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let identity = |found: &mut Value, value: Value| found["identity"] = value;
        let registry = json!([{"server": "example.azurecr.io", "identity": MI}]);
        let live = |change: &dyn Fn(&mut Value)| {
            let mut found = found(IMAGE, Some(OWNER));
            found["properties"]["configuration"]["registries"] = registry.clone();
            identity(
                &mut found,
                json!({"type": "UserAssigned", "userAssignedIdentities": {
                    MI: {"principalId": "p", "clientId": "c"}
                }}),
            );
            change(&mut found);
            ok(found)
        };
        let current = || page(vec![entry("app-1--r1", true, 1, IMAGE)], None);
        type Change = Box<dyn Fn(&mut Value)>;
        let steps: Vec<(String, Change)> = vec![
            // Exactly as declared, with ARM's echoed IDs.
            ("same".into(), Box::new(|_| {})),
            (
                "registry password".into(),
                Box::new(|f| {
                    f["properties"]["configuration"]["registries"][0]["passwordSecretRef"] =
                        json!("other")
                }),
            ),
            // The identity key recased by ARM.
            (
                "recased".into(),
                Box::new(|f| {
                    f["identity"]["userAssignedIdentities"] = json!({MI.to_ascii_lowercase(): {}})
                }),
            ),
            // A second identity added out of band.
            (
                "extra".into(),
                Box::new(|f| {
                    f["identity"]["userAssignedIdentities"][MI.replace("/reader", "/writer")] =
                        json!({})
                }),
            ),
            // Another identity instead.
            (
                "other".into(),
                Box::new(|f| {
                    f["identity"]["userAssignedIdentities"] =
                        json!({MI.replace("/reader", "/writer"): {}})
                }),
            ),
            // A system-assigned identity as well.
            (
                "system".into(),
                Box::new(|f| f["identity"]["type"] = json!("SystemAssigned, UserAssigned")),
            ),
            // No identity at all.
            (
                "missing".into(),
                Box::new(|f| {
                    f.as_object_mut().unwrap().remove("identity");
                }),
            ),
            // A second spelling of the key.
            (
                "twin".into(),
                Box::new(|f| f["Identity"] = json!({"type": "SystemAssigned"})),
            ),
        ];
        let mut answers = vec![token()];
        for (_, change) in &steps {
            answers.push(on(line("GET", &id), live(change.as_ref())));
            answers.push(on(line("GET", &list), current()));
        }
        // A body stating no identity (a writer's) is not compared.
        answers.push(token());
        answers.push(on(line("GET", &id), live(&|_| {})));
        answers.push(on(line("GET", &list), current()));
        let fake = serve(listener, answers);
        let mut body = desired(IMAGE);
        body["properties"]["configuration"]["registries"] = registry;
        identity(
            &mut body,
            json!({"type": "UserAssigned", "userAssignedIdentities": {MI: {}}}),
        );
        let arm = adapter(&base, vec![(id.clone(), body)], None);
        for (name, _) in &steps {
            let drift = !matches!(name.as_str(), "same" | "recased");
            assert_eq!(arm.read(&id).unwrap().unwrap().mounts, drift, "{name}");
        }
        let writer = adapter(&base, mapped(&id), None);
        assert!(!writer.read(&id).unwrap().unwrap().mounts);
        fake.finish();
    }

    /// `found` (a live app readback) listing the secrets a reader at
    /// generation `g` with token secret `token` references, by name only:
    /// ARM never echoes a secret's value on a read.
    fn materialized(mut found: Value, g: u32, token: Option<&str>) -> Value {
        let mut names: Vec<Value> = [
            "archive-target",
            "backend-trust",
            "control-target",
            "reader-config",
            "verify",
        ]
        .iter()
        .map(|prefix| json!({"name": format!("{prefix}-g{g}")}))
        .collect();
        names.extend(token.map(|token| json!({"name": token})));
        found["properties"]["configuration"]["secrets"] = Value::Array(names);
        found
    }

    /// ha-reader-materialization-contract: the subset digest never sees
    /// `configuration.secrets` (the desired body carries none), so a reader
    /// whose desired body declares the layout is compared on the live read:
    /// its secrets must be exactly the declared generation's projections and
    /// the token its env references, by name, with nothing but a name.
    /// Presence by name only, never proof of any secret's contents.
    #[test]
    fn a_read_reports_a_secret_set_other_than_the_declared_generation() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let current = || page(vec![delivered(entry("app-1--r1", true, 1, IMAGE), 3)], None);
        fn secrets(f: &Value) -> Vec<Value> {
            f["properties"]["configuration"]["secrets"]
                .as_array()
                .unwrap()
                .clone()
        }
        type Change = Box<dyn Fn(&mut Value)>;
        let steps: Vec<(&str, Change)> = vec![
            ("same", Box::new(|_| {})),
            // ARM's null members are not declarations.
            (
                "null value",
                Box::new(|f| f["properties"]["configuration"]["secrets"][0]["value"] = json!(null)),
            ),
            // Listed in another order.
            (
                "reordered",
                Box::new(|f| {
                    let mut all = secrets(f);
                    all.reverse();
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // Another generation's secrets as well (a racing or replayed
            // rotation): not this generation's exact set.
            (
                "extra generation",
                Box::new(|f| {
                    let extra = materialized(json!({}), 4, Some("reader-token"));
                    let mut all = secrets(f);
                    all.extend(
                        extra["properties"]["configuration"]["secrets"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .take(5)
                            .cloned(),
                    );
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // Only another generation's.
            (
                "other generation",
                Box::new(|f| *f = materialized(f.clone(), 4, Some("reader-token"))),
            ),
            // An out-of-band secret.
            (
                "extra",
                Box::new(|f| {
                    let mut all = secrets(f);
                    all.push(json!({"name": "other"}));
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // A projection's secret missing (never materialized).
            (
                "missing",
                Box::new(|f| {
                    let mut all = secrets(f);
                    all.remove(4);
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // The token's secret missing.
            (
                "no token",
                Box::new(|f| {
                    let mut all = secrets(f);
                    all.pop();
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // None listed at all.
            (
                "none",
                Box::new(|f| {
                    f["properties"]["configuration"]
                        .as_object_mut()
                        .unwrap()
                        .remove("secrets");
                }),
            ),
            // A name listed twice.
            (
                "duplicate",
                Box::new(|f| {
                    let mut all = secrets(f);
                    all.push(all[0].clone());
                    f["properties"]["configuration"]["secrets"] = Value::Array(all);
                }),
            ),
            // Another letter case.
            (
                "recased",
                Box::new(|f| {
                    f["properties"]["configuration"]["secrets"][0]["name"] =
                        json!("ARCHIVE-TARGET-G3")
                }),
            ),
            // A Key Vault reference instead of a platform secret.
            (
                "key vault",
                Box::new(|f| {
                    f["properties"]["configuration"]["secrets"][1]["keyVaultUrl"] =
                        json!("https://kv.vault.azure.net/secrets/x");
                    f["properties"]["configuration"]["secrets"][1]["identity"] = json!("system");
                }),
            ),
            // An echoed value.
            (
                "value",
                Box::new(|f| f["properties"]["configuration"]["secrets"][2]["value"] = json!("v")),
            ),
            // Not a list, or an entry without a name.
            (
                "not a list",
                Box::new(|f| f["properties"]["configuration"]["secrets"] = json!({})),
            ),
            (
                "unnamed",
                Box::new(|f| f["properties"]["configuration"]["secrets"][0] = json!({})),
            ),
            // A second spelling of the key.
            (
                "twin",
                Box::new(|f| f["properties"]["configuration"]["Secrets"] = json!([])),
            ),
        ];
        let mut answers = vec![token()];
        for (_, change) in &steps {
            let mut found = materialized(
                delivered(found(IMAGE, Some(OWNER)), 3),
                3,
                Some("reader-token"),
            );
            found["properties"]["template"]["containers"][0]["env"] =
                json!([{"name": "VLITE_AUTH_TOKEN", "secretRef": "reader-token"}]);
            change(&mut found);
            answers.push(on(line("GET", &id), ok(found)));
            answers.push(on(line("GET", &list), current()));
        }
        // A body declaring no reader layout (a writer's) is not compared.
        answers.push(token());
        answers.push(on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))));
        answers.push(on(
            line("GET", &list),
            page(vec![entry("app-1--r1", true, 1, IMAGE)], None),
        ));
        let fake = serve(listener, answers);
        let mut body = delivered(desired(IMAGE), 3);
        body["properties"]["template"]["containers"][0]["env"] =
            json!([{"name": "VLITE_AUTH_TOKEN", "secretRef": "reader-token"}]);
        let arm = adapter(&base, vec![(id.clone(), body)], None);
        for (name, _) in &steps {
            let drift = !matches!(*name, "same" | "null value" | "reordered");
            assert_eq!(arm.read(&id).unwrap().unwrap().mounts, drift, "{name}");
        }
        let writer = adapter(&base, mapped(&id), None);
        assert!(!writer.read(&id).unwrap().unwrap().mounts);
        fake.finish();
    }
    #[test]
    fn the_owner_is_the_reserved_tag_in_any_case() {
        let (listener, base) = bind();
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let tagged = |tags: Value| {
            ok(json!({"id": env, "tags": tags, "properties": {"provisioningState": "Succeeded"}}))
        };
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &env), tagged(json!({"VLITE-TENANT": OWNER}))),
                on(line("GET", &env), tagged(json!({"team": "data"}))),
                on(line("GET", &env), tagged(Value::Null)),
                on(line("GET", &env), ok(json!({"id": env, "properties": {}}))),
                on(line("GET", &env), tagged(json!({"vlite-tenant": 7}))),
                on(
                    line("GET", &env),
                    tagged(json!({"vlite-tenant": OWNER, "Vlite-Tenant": OWNER})),
                ),
                on(line("GET", &env), tagged(json!(["vlite-tenant"]))),
                on(line("GET", &env), status(500)),
                on(line("GET", &env), reply(200, &[], "[]")),
                dropped(line("GET", &env)),
            ],
        );
        let arm = adapter(&base, vec![], None);
        let owner = || arm.read(&env).map(|found| found.unwrap().owner);
        assert_eq!(owner(), Ok(Some(OWNER.to_owned())));
        assert_eq!(owner(), Ok(None));
        assert_eq!(owner(), Ok(None));
        assert_eq!(owner(), Ok(None));
        for _ in 0..6 {
            assert_eq!(owner(), Err(ArmError::Unknown));
        }
        fake.finish();
    }

    #[test]
    fn an_unprovable_inventory_is_incomplete() {
        let (elsewhere, other) = bind();
        let other_fake = serve(elsewhere, vec![]);
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let skip = |n: usize| format!("{list}?api-version={API_VERSION}&$skiptoken={n}");
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(OWNER))));
        let mut steps = vec![token(), ours()];
        // More than 20 pages: exactly 20 are read.
        steps.push(on(
            line("GET", &list),
            page(vec![], Some(&format!("{base}{}", skip(1)))),
        ));
        for n in 1..20 {
            let next = format!("{base}{}", skip(n + 1));
            steps.push(on(format!("GET {}", skip(n)), page(vec![], Some(&next))));
        }
        let template = template(IMAGE);
        let malformed = [
            json!({"properties": {"active": true, "template": template}}),
            json!({"name": "", "properties": {"active": true, "template": template}}),
            json!({"name": "a/b", "properties": {"active": true, "template": template}}),
            json!({"name": "a?b", "properties": {"active": true, "template": template}}),
            json!({"name": "r".repeat(129), "properties": {"active": true, "template": template}}),
            json!({"name": "r1", "properties": {"template": template}}),
            json!({"name": "r1", "properties": {"active": "true", "template": template}}),
            json!({"name": "r1", "properties": {"active": false, "replicas": -1, "template": template}}),
            json!({"name": "r1", "properties": {"active": false, "replicas": "1", "template": template}}),
            json!({"name": "r1", "properties": {"active": false, "replicas": null, "template": template}}),
            json!({"name": "r1", "properties": {"active": false, "replicas": 1.5, "template": template}}),
            // A missing replica count is unknown, never zero.
            json!({"name": "r1", "properties": {"active": false, "template": template}}),
            json!({"name": "r1", "properties": {"active": true, "template": template}}),
            json!({"name": "r1", "properties": {"active": true}}),
            json!({"name": "r1", "properties": {"active": true, "template": "t"}}),
            json!({"name": "r1"}),
            json!("r1"),
        ];
        let answers = [
            page(
                vec![
                    entry("app-1--r1", true, 1, IMAGE),
                    entry("APP-1--R1", false, 0, IMAGE),
                ],
                None,
            ),
            ok(json!({ "nextLink": null })),
            ok(json!({"value": {}})),
            ok(json!({"value": [], "nextLink": 7})),
            ok(json!({"value": [], "nextLink": "not a url"})),
            page(
                vec![],
                Some(&format!("{other}{list}?api-version={API_VERSION}")),
            ),
            reply(200, &[], "not json"),
            status(500),
            status(404),
        ];
        for answer in malformed
            .iter()
            .map(|item| page(vec![item.clone()], None))
            .chain(answers.iter().cloned())
        {
            steps.push(ours());
            steps.push(on(line("GET", &list), answer));
        }
        // A replica count spelled as an integral float still counts.
        let mut float = entry("app-1--r1", false, 0, IMAGE);
        float["properties"]["replicas"] = json!(2.0);
        steps.push(ours());
        steps.push(on(line("GET", &list), page(vec![float], None)));
        let fake = serve(listener, steps);
        let arm = adapter(&base, mapped(&id), None);
        let revisions = || arm.read(&id).unwrap().unwrap().revisions;
        assert_eq!(revisions(), Revisions::Incomplete);
        for case in malformed.iter().map(Value::to_string).chain(answers) {
            assert_eq!(revisions(), Revisions::Incomplete, "{case}");
        }
        assert_eq!(
            revisions(),
            Revisions::Complete(vec![Revision {
                name: "app-1--r1".into(),
                active: true,
                config_digest: digest::config_digest(&desired(IMAGE)),
            }])
        );
        fake.finish();
        assert!(other_fake.finish().is_empty());
    }

    #[test]
    fn an_inventory_holds_only_the_apps_own_revisions() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let own = format!("{list}/app-1--r1");
        // The name and ID shape a retained 2026-07-01 probe listed (and read
        // directly) for its app.
        let probe = app("stop-app-bff6d3c4e2");
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(OWNER))));
        let listed = |items: Vec<Value>| on(line("GET", &list), page(items, None));
        // An inactive revision listed as `name` without an ID...
        let named = |name: &str| {
            let mut item = entry(name, false, 0, IMAGE);
            item.as_object_mut().unwrap().remove("id");
            item
        };
        // ...and app-1--r1 listed under `listed_id`.
        let listed_as = |listed_id: Value| {
            let mut item = entry("app-1--r1", false, 0, IMAGE);
            item["id"] = listed_id;
            item
        };
        let names = [
            "app-10--r1",
            "app-1-x--r1",
            "app-2--r1",
            "app-1--",
            "app-1",
            "app-1-r1",
            "r1",
        ];
        let ids = [
            json!(format!("{}/revisions/app-1--r1", app("app-2"))),
            json!(format!("{list}/app-1--r2")),
            json!(format!("{own}/replicas/x")),
            json!(id),
            json!(own.replace("rg-1", "rg-2")),
            json!(own.replace("Microsoft.App", "Microsoft.Web")),
            json!("app-1--r1"),
            json!(7),
            Value::Null,
        ];
        // ...and app-1--r1 listed as `listed_type` (when listed, a revision).
        let typed = |listed_type: Option<Value>| {
            let mut item = entry("app-1--r1", false, 0, IMAGE);
            match listed_type {
                Some(listed_type) => item["type"] = listed_type,
                None => {
                    item.as_object_mut().unwrap().remove("type");
                }
            }
            item
        };
        let types = [
            json!("Microsoft.App/containerApps"),
            json!("Microsoft.App/containerApps/revisions/replicas"),
            json!("Microsoft.App/jobs/revisions"),
            json!("Microsoft.Web/containerApps/revisions"),
            json!(""),
            json!(7),
            Value::Null,
        ];
        let mut steps = vec![token()];
        for item in names
            .into_iter()
            .map(&named)
            .chain(ids.iter().cloned().map(&listed_as))
            .chain(types.iter().cloned().map(Some).map(&typed))
        {
            steps.extend([ours(), listed(vec![item])]);
        }
        // Another app's flagged revision beside our own.
        let mixed = vec![
            entry("app-1--r1", true, 1, IMAGE),
            entry("app-2--r1", true, 1, IMAGE),
        ];
        steps.extend([ours(), listed(mixed)]);
        steps.extend([ours(), listed(vec![named("app-2--r1")])]);
        // ARM IDs and names compare ASCII case-insensitively; the ID is optional.
        let recased = own.replace("resourceGroups/rg-1", "resourcegroups/RG-1");
        steps.extend([ours(), listed(vec![named("app-1--r1")])]);
        steps.extend([ours(), listed(vec![listed_as(json!(recased))])]);
        steps.extend([ours(), listed(vec![entry("APP-1--R1", false, 0, IMAGE)])]);
        // So do types; the type is optional too.
        let retyped = json!("microsoft.app/ContainerApps/REVISIONS");
        steps.extend([ours(), listed(vec![typed(Some(retyped))])]);
        steps.extend([ours(), listed(vec![typed(None)])]);
        let mut probe_resource = found(IMAGE, None);
        probe_resource["id"] = json!(probe);
        steps.push(on(line("GET", &probe), ok(probe_resource)));
        steps.push(on(
            line("GET", &format!("{probe}/revisions")),
            page(
                vec![entry("stop-app-bff6d3c4e2--observe", true, 1, IMAGE)],
                None,
            ),
        ));
        let fake = serve(listener, steps);
        let arm = adapter(&base, mapped(&id), None);
        let revisions = || arm.read(&id).unwrap().unwrap().revisions;
        for case in names
            .iter()
            .map(|name| name.to_string())
            .chain(ids.iter().map(Value::to_string))
            .chain(types.iter().map(Value::to_string))
        {
            assert_eq!(revisions(), Revisions::Incomplete, "{case}");
        }
        // Another app's revision beside our own leaves ours unproven.
        assert_eq!(revisions(), Revisions::Incomplete);
        // Another app's stopped revision never proves ours stopped.
        assert_eq!(arm.poll(&v1(format!("stop:{id}"))), Err(ArmError::Unknown));
        let digest = digest::config_digest(&desired(IMAGE));
        for name in [
            "app-1--r1",
            "app-1--r1",
            "APP-1--R1",
            "app-1--r1",
            "app-1--r1",
        ] {
            assert_eq!(
                revisions(),
                Revisions::Complete(vec![Revision {
                    name: name.into(),
                    active: false,
                    config_digest: digest.clone(),
                }]),
                "{name}"
            );
        }
        assert_eq!(
            arm.read(&probe).unwrap().unwrap().revisions,
            Revisions::Complete(vec![Revision {
                name: "stop-app-bff6d3c4e2--observe".into(),
                active: true,
                config_digest: "unmapped".into(),
            }])
        );
        fake.finish();
    }

    #[test]
    fn next_pages_continue_only_the_apps_revision_list() {
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let pinned = format!("api-version={API_VERSION}");
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(OWNER))));
        // The first page of app-1's list, linking to `next` under `base`.
        let first = |base: &str, next: &str, active: bool| {
            let items = vec![entry("app-1--r1", active, u64::from(active), IMAGE)];
            on(
                line("GET", &list),
                page(items, Some(&format!("{base}{next}"))),
            )
        };
        let elsewhere = [
            format!("{}/revisions?{pinned}&$skiptoken=2", app("app-2")),
            format!("{}?{pinned}&$skiptoken=2", list.replace("rg-1", "rg-2")),
            format!("{id}?{pinned}"),
            format!("{list}/app-1--r1?{pinned}"),
            format!("{SCOPE}/containerApps?{pinned}"),
            format!("{list}?api-version=2024-03-01&$skiptoken=2"),
            format!("{list}?{pinned}&{pinned}&$skiptoken=2"),
            format!("{list}?{pinned}&$filter=properties/active%20eq%20false&$skiptoken=2"),
            format!("{list}?{pinned}&%24FILTER=x&$skiptoken=2"),
        ];
        for next in &elsewhere {
            let (listener, base) = bind();
            let fake = serve(listener, vec![token(), ours(), first(&base, next, false)]);
            let arm = adapter(&base, mapped(&id), None);
            let revisions = arm.read(&id).unwrap().unwrap().revisions;
            assert_eq!(revisions, Revisions::Incomplete, "{next}");
            // The link itself is never requested.
            fake.finish();
        }
        // An active revision on such a page still leaves it incomplete.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![token(), ours(), first(&base, &elsewhere[0], true)],
        );
        let arm = adapter(&base, mapped(&id), None);
        let revisions = arm.read(&id).unwrap().unwrap().revisions;
        assert_eq!(revisions, Revisions::Incomplete);
        fake.finish();
        // The provider may recase the path and add its own continuation.
        let (listener, base) = bind();
        let recased = list
            .replace("resourceGroups/rg-1", "resourcegroups/RG-1")
            .replace("containerApps", "containerapps");
        let next = format!("{recased}?$skipToken=abc&{pinned}");
        let fake = serve(
            listener,
            vec![
                token(),
                ours(),
                first(&base, &next, false),
                on(
                    format!("GET {next}"),
                    page(vec![entry("app-1--r2", true, 1, IMAGE)], None),
                ),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let digest = digest::config_digest(&desired(IMAGE));
        assert_eq!(
            arm.read(&id).unwrap().unwrap().revisions,
            Revisions::Complete(vec![
                Revision {
                    name: "app-1--r1".into(),
                    active: false,
                    config_digest: digest.clone(),
                },
                Revision {
                    name: "app-1--r2".into(),
                    active: true,
                    config_digest: digest,
                },
            ])
        );
        fake.finish();
    }

    #[test]
    fn a_next_page_without_api_version_uses_the_current_pinned_version() {
        let (listener, base) = bind();
        let id = app("app-1");
        let list = format!("{id}/revisions");
        let next = format!("{list}?$skiptoken=abc");
        let arm = adapter(&base, mapped(&id), None);
        let normalized = arm
            .continuation(&id, &format!("{base}{next}"), API_VERSION)
            .unwrap();
        let query: Vec<_> = normalized
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        assert_eq!(
            query,
            vec![
                ("$skiptoken".to_owned(), "abc".to_owned()),
                ("api-version".to_owned(), API_VERSION.to_owned()),
            ]
        );
        let second_request = format!("GET {}?{}", normalized.path(), normalized.query().unwrap());
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(
                    line("GET", &list),
                    page(
                        vec![entry("app-1--r1", false, 0, IMAGE)],
                        Some(&format!("{base}{next}")),
                    ),
                ),
                on(
                    second_request,
                    page(vec![entry("app-1--r2", true, 1, IMAGE)], None),
                ),
            ],
        );
        let digest = digest::config_digest(&desired(IMAGE));
        assert_eq!(
            arm.read(&id).unwrap().unwrap().revisions,
            Revisions::Complete(vec![
                Revision {
                    name: "app-1--r1".into(),
                    active: false,
                    config_digest: digest.clone(),
                },
                Revision {
                    name: "app-1--r2".into(),
                    active: true,
                    config_digest: digest,
                },
            ])
        );
        fake.finish();
    }

    #[test]
    fn storages_and_environments_have_no_revisions() {
        let (listener, base) = bind();
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let storage = format!("{env}/storages/share-1");
        let share = json!({"properties": {"azureFile": {
            "accountName": "account", "shareName": "share", "accessMode": "ReadWrite"
        }}});
        let environment = json!({"location": "westus2"});
        let mut stored = share.clone();
        stored["id"] = json!(storage);
        stored["name"] = json!("share-1");
        let state = |state: &str| {
            ok(
                json!({"id": env, "location": "West US 2", "properties": {"provisioningState": state}}),
            )
        };
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &storage), ok(stored)),
                on(line("GET", &env), state("Succeeded")),
                on(line("GET", &env), state("Waiting")),
                on(line("GET", &storage), status(404)),
            ],
        );
        let bodies = vec![
            (storage.clone(), share.clone()),
            (env.clone(), environment.clone()),
        ];
        let arm = adapter(&base, bodies, None);
        let observed = |body: &Value, succeeded: bool| {
            Ok(Some(Observed {
                owner: None,
                config_digest: digest::config_digest(body),
                succeeded,
                revisions: Revisions::NotApplicable,
                mounts: false,
            }))
        };
        // A storage has no provisioning state: present is succeeded.
        assert_eq!(arm.read(&storage), observed(&share, true));
        assert_eq!(arm.read(&env), observed(&environment, true));
        assert_eq!(arm.read(&env), observed(&environment, false));
        assert_eq!(arm.read(&storage), Ok(None));
        fake.finish();
    }

    // ------------------------------------------------------------- poll

    #[test]
    fn polls_end_only_on_terminal_arm_states() {
        let (listener, base) = bind();
        let id = app("app-1");
        let storage = format!("{SCOPE}/managedEnvironments/env-1/storages/share-1");
        let path = format!("/operations/op-1?api-version={API_VERSION}");
        let operation = format!("GET {path}");
        let state = |state: &str| {
            let mut echo = found(IMAGE, Some(OWNER));
            echo["properties"]["provisioningState"] = json!(state);
            ok(echo)
        };
        let failed = json!({"status": "Failed", "error": {"code": "ContainerAppOperationError", "message": "m"}});
        let fake = serve(
            listener,
            vec![
                token(),
                on(&operation, ok(failed)),
                on(&operation, ok(json!({"status": "Canceled"}))),
                on(&operation, ok(json!({"status": "Deleting"}))),
                on(&operation, ok(json!({"state": "Succeeded"}))),
                on(&operation, reply(200, &[], "not json")),
                on(&operation, arm_error(404, "NotFound")),
                on(line("GET", &id), status(500)),
                on(&operation, arm_error(500, "InternalServerError")),
                on(line("GET", &id), state("Succeeded")),
                on(&operation, status(202)),
                on(line("GET", &id), state("InProgress")),
                on(&operation, arm_error(400, "InvalidRequest")),
                on(&operation, arm_error(409, "Conflict")),
                on(&operation, arm_error(422, "Unprocessable")),
                on(&operation, reply(400, &[], "")),
                on(line("GET", &id), status(500)),
                on(&operation, arm_error(401, "InvalidAuthenticationToken")),
                on(line("GET", &id), state("InProgress")),
                on(&operation, arm_error(404, "NotFound")),
                on(line("GET", &id), status(500)),
                on(&operation, arm_error(429, "TooManyRequests")),
                on(line("GET", &id), state("Failed")),
                on(&operation, arm_error(500, "InternalServerError")),
                on(line("GET", &id), state("Succeeded")),
                dropped(&operation),
                on(&operation, status(202)),
                on(&operation, status(204)),
                on(&operation, ok(found(IMAGE, Some(OWNER)))),
                on(&operation, reply(201, &[], "")),
                on(line("GET", &id), state("Succeeded")),
                on(line("GET", &id), state("InProgress")),
                on(line("GET", &id), state("Failed")),
                on(line("GET", &id), state("Canceled")),
                on(line("GET", &id), status(404)),
                on(line("GET", &id), status(500)),
                on(
                    line("GET", &storage),
                    ok(json!({"id": storage, "properties": {}})),
                ),
                on(line("GET", &id), status(500)),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &format!("{id}/revisions")), status(500)),
                on(line("GET", &id), status(500)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let resource = v1(format!("resource:{id}"));
        let asynchronous = v1(format!("async:{base}{path} resource:{id}"));
        let location = v1(format!("location:{base}{path} resource:{id}"));
        let failed = |code: &str| Ok(Poll::Failed(code.into()));
        // Azure-AsyncOperation: only ARM's terminal states end the wait.
        assert_eq!(
            arm.poll(&asynchronous),
            failed("ContainerAppOperationError")
        );
        assert_eq!(arm.poll(&asynchronous), failed("Canceled"));
        assert_eq!(arm.poll(&asynchronous), Ok(Poll::Running));
        for _ in 0..2 {
            assert_eq!(arm.poll(&asynchronous), Err(ArmError::Unknown));
        }
        // Any other reply is replaced by the resource readback.
        assert_eq!(arm.poll(&asynchronous), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&asynchronous), Ok(Poll::Succeeded));
        assert_eq!(arm.poll(&asynchronous), Ok(Poll::Running));
        // Location: a definitive ARM error fails; anything else unclear is
        // replaced by the resource readback.
        assert_eq!(arm.poll(&location), failed("InvalidRequest"));
        assert_eq!(arm.poll(&location), failed("Conflict"));
        assert_eq!(arm.poll(&location), failed("Unprocessable"));
        assert_eq!(arm.poll(&location), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&location), Ok(Poll::Running));
        assert_eq!(arm.poll(&location), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&location), failed("Failed"));
        assert_eq!(arm.poll(&location), Ok(Poll::Succeeded));
        // No reply at all is unknown.
        assert_eq!(arm.poll(&location), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&location), Ok(Poll::Running));
        for _ in 0..3 {
            assert_eq!(arm.poll(&location), Ok(Poll::Succeeded));
        }
        // The resource's own provisioning state.
        assert_eq!(arm.poll(&resource), Ok(Poll::Succeeded));
        assert_eq!(arm.poll(&resource), Ok(Poll::Running));
        assert_eq!(arm.poll(&resource), failed("Failed"));
        assert_eq!(arm.poll(&resource), failed("Canceled"));
        for _ in 0..2 {
            assert_eq!(arm.poll(&resource), Err(ArmError::Unknown));
        }
        assert_eq!(
            arm.poll(&v1(format!("resource:{storage}"))),
            Ok(Poll::Succeeded)
        );
        assert_eq!(
            arm.poll(&v1(format!("absent:{id}"))),
            Err(ArmError::Unknown)
        );
        // A stop is proven only by a complete inventory.
        assert_eq!(arm.poll(&v1(format!("stop:{id}"))), Err(ArmError::Unknown));
        assert_eq!(arm.poll(&v1(format!("stop:{id}"))), Err(ArmError::Unknown));
        fake.finish();
    }

    #[test]
    fn malformed_handles_are_unknown_without_a_request() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let arm = adapter(&base, mapped(&id), None);
        let monitor = format!("{base}/operations/x");
        let storage = format!("{SCOPE}/managedEnvironments/env-1/storages/share-1");
        for handle in [
            String::new(),
            "async:".into(),
            "async:not a url".into(),
            format!("location:ftp{}", base.trim_start_matches("http")),
            format!("async:{}", base.replace("127.0.0.1", "localhost")),
            // A monitor needs a fallback that is itself a final handle.
            format!("async:{monitor}"),
            format!("location:{monitor} "),
            format!("async:{monitor} resource:app-1"),
            format!("async:{monitor} location:{monitor} resource:{id}"),
            format!("location:{monitor} stop:{id}"),
            format!("async:{monitor} resource:{id} x"),
            "resource:app-1".into(),
            format!("absent:{id}/x"),
            format!("stop:{SCOPE}/managedEnvironments/env-1"),
            format!("update:{storage}"),
            format!("update:{id} "),
            format!("update:{id}"),
            format!("update:{id}@"),
            format!("update:{id}@abc"),
            format!("update:{id}@{}", "A".repeat(64)),
            format!("update:{id}@{}@{}", "a".repeat(64), "a".repeat(64)),
            format!("update:{storage}@{}", "a".repeat(64)),
            format!("stop-failed:{id}"),
            format!("stop-failed:{id}@"),
            format!("stop-failed:{id}@bad code"),
            format!("stop-failed:{storage}@Conflict"),
            format!("location:{monitor} stop-failed:{id}@Conflict"),
            format!("async:{monitor} update:{id}@{} x", "a".repeat(64)),
            format!("unknown:{id}"),
            format!("RESOURCE:{id}"),
            id.clone(),
        ] {
            assert_eq!(arm.poll(&handle), Err(ArmError::Unknown), "{handle}");
            assert_eq!(arm.poll(&v1(&handle)), Err(ArmError::Unknown), "{handle}");
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn an_expired_monitor_falls_back_to_its_handle() {
        let (listener, base) = bind();
        let id = app("app-1");
        let path = format!("/operations/op-1?api-version={API_VERSION}");
        let operation = format!("GET {path}");
        let fake = serve(
            listener,
            vec![
                token(),
                on(&operation, arm_error(404, "NotFound")),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(&operation, status(410)),
                on(line("GET", &id), status(404)),
                on(&operation, arm_error(404, "NotFound")),
                on(line("GET", &id), ok(found("other", Some(OWNER)))),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let monitor = format!("{base}{path}");
        assert_eq!(
            arm.poll(&v1(format!("async:{monitor} resource:{id}"))),
            Ok(Poll::Succeeded)
        );
        assert_eq!(
            arm.poll(&v1(format!("location:{monitor} absent:{id}"))),
            Ok(Poll::Succeeded)
        );
        // An update's fallback still wants the desired configuration.
        let sent = digest::config_digest(&desired(IMAGE));
        assert_eq!(
            arm.poll(&v1(format!("async:{monitor} update:{id}@{sent}"))),
            Ok(Poll::Running)
        );
        fake.finish();
    }

    #[test]
    fn an_update_succeeds_only_on_the_desired_configuration() {
        let (listener, base) = bind();
        let id = app("app-1");
        let stale = |image: &str, state: &str| {
            let mut echo = found(image, Some(OWNER));
            echo["properties"]["provisioningState"] = json!(state);
            ok(echo)
        };
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), stale("other", "Succeeded")),
                on(line("GET", &id), stale("other", "Failed")),
                on(line("GET", &id), stale("other", "Canceled")),
                on(line("GET", &id), stale(IMAGE, "Failed")),
                on(line("GET", &id), stale(IMAGE, "Canceled")),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        let update = v1(format!(
            "update:{id}@{}",
            digest::config_digest(&desired(IMAGE))
        ));
        // Any terminal state of the previous configuration is still settling.
        for _ in 0..3 {
            assert_eq!(arm.poll(&update), Ok(Poll::Running));
        }
        assert_eq!(arm.poll(&update), Ok(Poll::Failed("Failed".into())));
        assert_eq!(arm.poll(&update), Ok(Poll::Failed("Canceled".into())));
        assert_eq!(arm.poll(&update), Ok(Poll::Succeeded));
        assert_eq!(arm.poll(&update), Err(ArmError::Unknown));
        let older = v1(format!(
            "update:{id}@{}",
            digest::config_digest(&desired("other"))
        ));
        assert_eq!(arm.poll(&older), Err(ArmError::Unknown));
        // Without a profile body to project onto nothing is called.
        let other = format!(
            "update:{}@{}",
            app("app-2"),
            digest::config_digest(&desired(IMAGE))
        );
        assert_eq!(arm.poll(&v1(other)), Err(ArmError::Unknown));
        fake.finish();
    }

    #[test]
    fn every_handle_round_trips() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        let storage = format!("{SCOPE}/managedEnvironments/env-1/storages/share-1");
        let arm = adapter(&base, mapped(&id), None);
        let digest = digest::config_digest(&desired(IMAGE));
        let monitor = Url::parse(&format!("{base}/operations/op-1?api-version=1")).unwrap();
        let fallbacks = [
            Handle::Resource(&id, Type::ContainerApp),
            Handle::Resource(&storage, Type::Storage),
            Handle::Update(&id, &digest),
            Handle::Absent(&id),
            Handle::Absent(&storage),
        ];
        let mut handles = vec![
            Handle::Stop(&id),
            Handle::StopFailed(&id, "Conflict"),
            Handle::StopFailed(&id, "http_400"),
        ];
        for fallback in &fallbacks {
            handles.push(fallback.clone());
            handles.push(Handle::Async(monitor.clone(), Box::new(fallback.clone())));
            handles.push(Handle::Location(
                monitor.clone(),
                Box::new(fallback.clone()),
            ));
        }
        for handle in handles {
            let persisted = handle.persisted();
            assert_eq!(arm.handle(&persisted), Some(handle), "{persisted}");
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn persisted_resource_and_absent_handles_still_read_back() {
        let (listener, base) = bind();
        let id = app("app-1");
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(found(IMAGE, Some(OWNER)))),
                on(line("GET", &id), status(404)),
            ],
        );
        let arm = adapter(&base, mapped(&id), None);
        // A new create, update or delete is refused; one persisted earlier
        // still reads back.
        for (verb, code) in [
            (create(), "create_primitive_unproven"),
            (update(), "update_fence_unproven"),
            (Verb::Delete, "delete_fence_unproven"),
        ] {
            assert_eq!(arm.begin(&call(&id, verb)), Err(refused(code)));
        }
        assert_eq!(arm.poll(&v1(format!("resource:{id}"))), Ok(Poll::Succeeded));
        assert_eq!(arm.poll(&v1(format!("absent:{id}"))), Ok(Poll::Succeeded));
        assert!(
            fake.finish()
                .iter()
                .all(|s| s.line.starts_with("GET ") && s.body.is_empty())
        );
    }

    // ------------------------------------------------------ construction

    #[test]
    fn the_production_adapter_targets_the_public_endpoint_only() {
        let arm = ArmClient::new(BTreeMap::new(), IdentitySource::Imds, None).unwrap();
        assert_eq!(arm.base.as_str(), "https://management.azure.com/");
        let id = app("app-1");
        assert_eq!(
            arm.url(&id, "").as_str(),
            format!("https://management.azure.com{id}?api-version=2026-07-01")
        );
        let under = |url: &str| arm.under(&Url::parse(url).unwrap());
        assert!(under(
            "https://management.azure.com/subscriptions/x?api-version=1"
        ));
        assert!(under("https://MANAGEMENT.azure.com:443/x"));
        assert!(!under("http://management.azure.com/x"));
        assert!(!under("https://management.azure.com:444/x"));
        assert!(!under("https://management.azure.com.example.org/x"));
        assert!(!under("https://user@management.azure.com/x"));
        assert!(!under("https://example.org/https://management.azure.com/"));
        // A base path bounds the path too.
        let identity = IdentitySource::Imds;
        let arm = ArmClient::for_test("http://127.0.0.1:9/arm/", BTreeMap::new(), identity, None)
            .unwrap();
        assert_eq!(
            arm.url(&id, "/revisions").as_str(),
            format!("http://127.0.0.1:9/arm{id}/revisions?api-version=2026-07-01")
        );
        let under = |url: &str| arm.under(&Url::parse(url).unwrap());
        assert!(under("http://127.0.0.1:9/arm"));
        assert!(under("http://127.0.0.1:9/arm/x"));
        assert!(!under("http://127.0.0.1:9/army/x"));
        assert!(!under("http://127.0.0.1:9/arm/../x"));
        // An unusable endpoint or ambiguous profile IDs are refused.
        for base in ["not a url", "mailto:ops@example.org"] {
            let error = ArmClient::for_test(base, BTreeMap::new(), IdentitySource::Imds, None)
                .err()
                .unwrap();
            assert_eq!(error.status.as_u16(), 422);
        }
        let bodies = BTreeMap::from([
            (id.clone(), json!({})),
            (id.to_ascii_uppercase(), json!({})),
        ]);
        let error = ArmClient::new(bodies, IdentitySource::Imds, None)
            .err()
            .unwrap();
        assert_eq!(error.status.as_u16(), 422);
    }

    /// The reader delivery slice: no authorized source materializes the
    /// generation's ACA secrets (the PUT carries no `configuration.secrets`),
    /// so the production adapter is never built for a body declaring them.
    /// Writer bodies and the loopback adapter are unaffected.
    #[test]
    fn the_production_adapter_refuses_a_declared_reader_secret_delivery() {
        let id = app("app-1");
        let bodies = BTreeMap::from([(id.clone(), delivered(desired(IMAGE), 3))]);
        let error = ArmClient::new(bodies.clone(), IdentitySource::Imds, None)
            .err()
            .unwrap();
        assert_eq!(
            (error.status.as_u16(), error.code),
            (409, "reader_secret_source_unproven")
        );
        ArmClient::for_test("http://127.0.0.1:9/", bodies, IdentitySource::Imds, None).unwrap();
        // The layout exactly as `templates.ps1` generated it before W-AUTH
        // (batch 74).
        let mut generated = desired(IMAGE);
        generated["properties"]["template"]["volumes"] =
            serde_json::from_str(aca::GENERATED_READER_VOLUMES).unwrap();
        generated["properties"]["template"]["containers"][0]["volumeMounts"] =
            serde_json::from_str(aca::GENERATED_READER_MOUNTS).unwrap();
        // A malformed secret delivery never slips past the gate as "not a
        // delivery": mixed generations, a duplicated or extra projection,
        // an extra secret volume, a recased storage type or secrets list,
        // or a secret volume nested elsewhere.
        let secrets = |v: &mut Value| -> Vec<Value> {
            v["properties"]["template"]["volumes"][0]["secrets"]
                .as_array()
                .unwrap()
                .clone()
        };
        type Change = Box<dyn Fn(&mut Value)>;
        let malformed: Vec<Change> = vec![
            Box::new(|v| {
                v["properties"]["template"]["volumes"][0]["secrets"][1]["secretRef"] =
                    json!("backend-trust-g4")
            }),
            Box::new(move |v| {
                let mut s = secrets(v);
                s[4] = s[0].clone();
                v["properties"]["template"]["volumes"][0]["secrets"] = json!(s);
            }),
            Box::new(move |v| {
                let mut s = secrets(v);
                s.push(json!({"secretRef": "admin-token-g3", "path": "admin.json"}));
                v["properties"]["template"]["volumes"][0]["secrets"] = json!(s);
            }),
            Box::new(|v| {
                v["properties"]["template"]["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "more", "storageType": "Secret"}))
            }),
            Box::new(|v| {
                v["properties"]["template"]["volumes"][0]["storageType"] = json!("secret")
            }),
            Box::new(|v| {
                let volume = v["properties"]["template"]["volumes"][0]
                    .as_object_mut()
                    .unwrap();
                let list = volume.remove("secrets").unwrap();
                volume.insert("Secrets".into(), list);
            }),
            Box::new(|v| {
                v["properties"]["template"]["volumes"] = json!([]);
                v["properties"]["template"]["containers"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("volumeMounts");
                v["properties"]["Volumes"] = json!([{"name": "x", "storageType": "Secret"}]);
            }),
        ];
        for (at, body) in std::iter::once(generated.clone())
            .chain(malformed.iter().map(|change| {
                let mut body = delivered(desired(IMAGE), 3);
                change(&mut body);
                body
            }))
            .enumerate()
        {
            let error = ArmClient::new(
                BTreeMap::from([(id.clone(), body)]),
                IdentitySource::Imds,
                None,
            )
            .err()
            .unwrap_or_else(|| panic!("case {at} built"));
            assert_eq!(error.code, "reader_secret_source_unproven", "case {at}");
        }
        let mut writer = desired(IMAGE);
        writer["properties"]["template"]["volumes"] =
            json!([{"name": "data", "storageType": "AzureFile", "storageName": "vlite-data"}]);
        ArmClient::new(
            BTreeMap::from([(id.clone(), writer)]),
            IdentitySource::Imds,
            None,
        )
        .unwrap();
        // Storage without any secret volume is not a secret delivery.
        let mut scratch = desired(IMAGE);
        scratch["properties"]["template"]["volumes"] =
            json!([{"name": "scratch", "storageType": "EmptyDir"}]);
        ArmClient::new(BTreeMap::from([(id, scratch)]), IdentitySource::Imds, None).unwrap();
    }

    // ------------------------------------------------ worker round trip

    /// A submitted create of one writer app, accepted and reserved, and the
    /// loopback adapter the worker builds for it.
    struct Submitted {
        memory: Arc<Memory>,
        objects: Objects,
        ops: Operations,
        operation: String,
        owner: String,
        control: Vec<u8>,
    }

    const WORKER_CONTROL: &str = "control/state.json";

    impl Submitted {
        fn new() -> Self {
            Self::with_apps(&["app-1"])
        }

        /// A create of the owned writer apps `names`, in profile order.
        fn with_apps(names: &[&str]) -> Self {
            use super::super::Kind;
            const PREFIX: &str = "tenant-operations";
            const NOW: u64 = 1_700_000_000_000;
            const INIT: &str = r#"{"dimension":"from-approved-profile"}"#;
            let ids: Vec<String> = names.iter().map(|name| app(name)).collect();
            let resources: Vec<Value> = ids
                .iter()
                .map(|id| json!({"id": id, "ownership": "owned", "body": desired(IMAGE)}))
                .collect();
            let profile = json!({ "resources": resources }).to_string();
            let directory = tempfile::tempdir().unwrap();
            let store = tenants::Store::load(directory.path()).unwrap();
            let credentials = credentials::Store::load(directory.path()).unwrap();
            let memory = Arc::new(Memory::default());
            let objects = Objects::new(memory.clone(), WORKER_CONTROL);
            objects
                .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
                .unwrap();
            let ops = Operations::new(memory.clone(), PREFIX);
            let request = json!({
                "idempotency_key": "a",
                "request": {
                    "kind": "create",
                    "name": "contoso",
                    "max_vectors": 1000,
                    "writer_profile": sha256_hex(profile.as_bytes()),
                    "initialization": sha256_hex(INIT.as_bytes()),
                    "resources": ids,
                    "secret_versions": ["archive-sas@3"],
                    "archive_target": crate::server::tenant_provisioning::archive_target::tests::target(1),
                },
                "contents": [profile, INIT],
            });
            let submit = admin::Command::Submit {
                kind: Kind::Create,
                tenant: None,
                request: request.to_string().into_bytes(),
            };
            let deployments = admin::Deployments::new(memory.clone(), WORKER_CONTROL, PREFIX);
            let created = admin::run(&deployments, &store, None, submit, NOW).unwrap();
            let operation = created["operation"]["operation_id"]
                .as_str()
                .unwrap()
                .to_owned();
            let owner = format!(
                "vlite-tenant:{}",
                ops.load(&operation).unwrap().intent.tenant_id
            );
            let control = memory.raw(WORKER_CONTROL).unwrap();
            Self {
                memory,
                objects,
                ops,
                operation,
                owner,
                control,
            }
        }

        /// One worker attempt as `worker-1` with the test-only proofs, the
        /// only way past the preflight gates, through `ArmClient` at `base`.
        fn work(&self, base: &str, operation: Option<&str>) -> super::super::worker::Attempt {
            use super::super::aca::{BudgetApproval, Demand, Qualification, QuotaProof};
            use super::super::worker;
            let proofs = worker::Proofs {
                qualification: Some(Qualification::for_test()),
                quota: Some(QuotaProof::for_test(Demand {
                    apps: 10,
                    cores_milli: 10_000,
                    memory_mib: 100_000,
                })),
                budget: Some(BudgetApproval::for_test()),
                source: None,
            };
            let adapter = |_: Option<&str>,
                           bodies: &BTreeMap<String, Value>|
             -> Result<Box<dyn Arm>, ApiError> {
                let identity = IdentitySource::Platform {
                    endpoint: format!("{base}/msi/token"),
                    header: "hdr-secret".into(),
                };
                Ok(Box::new(ArmClient::for_test(
                    base,
                    bodies.clone(),
                    identity,
                    None,
                )?))
            };
            worker::work(
                &self.objects,
                &self.ops,
                &proofs,
                &adapter,
                operation,
                "worker-1",
                1_700_000_000_000,
            )
            .unwrap()
            .unwrap()
        }

        /// The single journal step, claimed by `worker-1`; no control write.
        fn step(&self) -> super::super::Step {
            let journal = self.ops.journal(&self.operation).unwrap();
            assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
            assert_eq!(journal.steps.len(), 1);
            assert_eq!(self.memory.raw(WORKER_CONTROL).unwrap(), self.control);
            journal.steps.into_iter().next().unwrap()
        }

        /// Claims for `worker-1` and journals app `name`'s create uncertain,
        /// as a dispatch before the refusal left it, with its persisted
        /// handle when `with_handle`. Returns its sequence and handle.
        fn dispatched(&self, name: &str, with_handle: bool) -> (u64, Option<String>) {
            let (id, owner, operation) = (app(name), &self.owner, &self.operation);
            let digest = digest::config_digest(&desired(IMAGE));
            let action = Action {
                resource: id.clone(),
                operation: "create-app".into(),
                request_digest: sha256_hex(
                    format!("{owner}\0{id}\0create-app\0{digest}").as_bytes(),
                ),
                destructive: false,
            };
            self.ops.claim(operation, "worker-1", None).unwrap();
            let Decision::Dispatch(sequence) =
                self.ops.record(operation, "worker-1", &action).unwrap()
            else {
                panic!("new create was not recorded");
            };
            if !with_handle {
                return (sequence, None);
            }
            // Stamped now: the worker's adapter keeps real time.
            let started = u64::try_from(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap()
                - 1_000;
            let handle = format!(
                "arm:1:{}",
                json!({"api": API_VERSION, "owner": owner, "started": started,
                    "deadline": started + POLL_BUDGET_MS, "op": format!("resource:{id}")})
            );
            self.ops
                .observe(operation, "worker-1", sequence, &handle)
                .unwrap();
            (sequence, Some(handle))
        }
    }

    /// Neither constructor's adapter can dispatch a new create or a new
    /// update: neither a create-only primitive nor a conditional update is
    /// proven for ACA.
    #[test]
    fn the_adapter_declares_new_creates_unproven() {
        let bodies = BTreeMap::from([(app("app-1"), desired(IMAGE))]);
        let production = ArmClient::new(bodies.clone(), IdentitySource::Imds, None).unwrap();
        assert!(!production.dispatches_new_creates());
        assert!(!production.dispatches_new_updates());
        let (_listener, base) = bind();
        let loopback = ArmClient::for_test(&base, bodies, IdentitySource::Imds, None).unwrap();
        assert!(!loopback.dispatches_new_creates());
        assert!(!loopback.dispatches_new_updates());
    }

    /// ITEM-022 wiring: a worker attempt whose operation is unclaimed would
    /// have to dispatch a new create, which this adapter cannot do, so it is
    /// blocked before the claim: no token, no request (not even the
    /// never-adopt pre-read), no journal and an untouched reservation, so a
    /// later attempt can still take it once a create primitive is proven.
    #[test]
    fn one_worker_attempt_refuses_a_new_writer_create_before_the_claim() {
        use super::super::worker;
        let submitted = Submitted::new();
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let journal = submitted.ops.journal(&submitted.operation).unwrap();
        let done = submitted.work(&base, None);
        assert_eq!(
            (done.outcome, done.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Blocked, Some("create_primitive_unproven"))
        );
        assert_eq!(done.intent.operation_id, submitted.operation);
        assert!(fake.finish().is_empty());
        assert_eq!(
            submitted.ops.journal(&submitted.operation).unwrap(),
            journal
        );
        assert!(journal.attempt.is_none() && journal.steps.is_empty());
        assert_eq!(
            submitted.memory.raw(WORKER_CONTROL).unwrap(),
            submitted.control
        );
        // Still selectable, and refused the same way again.
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let again = submitted.work(&base, None);
        assert_eq!(
            (again.outcome, again.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Blocked, Some("create_primitive_unproven"))
        );
        assert!(fake.finish().is_empty());
        assert_eq!(
            submitted.ops.journal(&submitted.operation).unwrap(),
            journal
        );
    }

    /// A create dispatched before the refusal and journaled uncertain with
    /// its handle is still resumed: the worker polls the persisted handle
    /// (never re-dispatching), then the exact readback settles `created`.
    #[test]
    fn a_worker_resumes_a_persisted_create_handle_through_the_adapter() {
        use super::super::worker;
        let submitted = Submitted::new();
        let id = app("app-1");
        let (owner, operation) = (&submitted.owner, &submitted.operation);
        let (_, handle) = submitted.dispatched("app-1", true);
        let (listener, base) = bind();
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(owner))));
        let fake = serve(
            listener,
            vec![
                token(),
                // The persisted handle's readback, then the driver's own.
                ours(),
                ours(),
                on(
                    line("GET", &format!("{id}/revisions")),
                    page(vec![entry("app-1--r2", true, 1, IMAGE)], None),
                ),
            ],
        );
        let done = submitted.work(&base, Some(operation));
        assert_eq!(
            (done.outcome, done.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Provisioned, None)
        );
        assert!(
            fake.finish()
                .iter()
                .all(|seen| !seen.line.starts_with("PUT"))
        );
        let step = submitted.step();
        assert_eq!(step.arm_operation, handle);
        assert_eq!(
            step.outcome,
            StepOutcome::Settled {
                observed: "created".into()
            }
        );
    }

    /// A same-attempt resume whose earlier create has a persisted handle and
    /// whose next owned app was never journaled: the handle is still polled
    /// and settled `created`, then the new create this adapter cannot make
    /// is blocked before its never-adopt pre-read, record or dispatch. The
    /// claim and the settled step stand; nothing is journaled for app-2.
    #[test]
    fn a_resume_polls_its_handle_then_blocks_the_next_new_create() {
        use super::super::worker;
        let submitted = Submitted::with_apps(&["app-1", "app-2"]);
        let id = app("app-1");
        let (owner, operation) = (&submitted.owner, &submitted.operation);
        let (_, handle) = submitted.dispatched("app-1", true);
        let (listener, base) = bind();
        let ours = || on(line("GET", &id), ok(found(IMAGE, Some(owner))));
        let fake = serve(
            listener,
            vec![
                token(),
                ours(),
                ours(),
                on(
                    line("GET", &format!("{id}/revisions")),
                    page(vec![entry("app-1--r2", true, 1, IMAGE)], None),
                ),
                // Nothing for app-2: no pre-read, no PUT.
            ],
        );
        let done = submitted.work(&base, Some(operation));
        assert_eq!(
            (done.outcome, done.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Blocked, Some("create_primitive_unproven"))
        );
        assert!(
            done.error
                .unwrap()
                .message
                .ends_with("stays claimed by attempt worker-1 until it is proven stopped")
        );
        fake.finish();
        let step = submitted.step();
        assert_eq!(step.action.resource, id);
        assert_eq!(step.arm_operation, handle);
        assert_eq!(
            step.outcome,
            StepOutcome::Settled {
                observed: "created".into()
            }
        );
        // Again: the settled step is reused and app-2 is blocked the same
        // way, with no request at all.
        let journal = submitted.ops.journal(operation).unwrap();
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let again = submitted.work(&base, Some(operation));
        assert_eq!(
            (again.outcome, again.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Blocked, Some("create_primitive_unproven"))
        );
        assert!(fake.finish().is_empty());
        assert_eq!(submitted.ops.journal(operation).unwrap(), journal);
    }

    /// An earlier create still uncertain stays `unknown` (never blocked or
    /// failed): its outcome is reconciled first, so the next owned app is
    /// never reached and nothing new is journaled.
    #[test]
    fn a_resume_with_an_uncertain_create_stays_unknown() {
        use super::super::worker;
        let submitted = Submitted::with_apps(&["app-1", "app-2"]);
        let id = app("app-1");
        let operation = &submitted.operation;
        submitted.dispatched("app-1", false);
        let journal = submitted.ops.journal(operation).unwrap();
        let (listener, base) = bind();
        // No handle to poll; the driver's readback finds nothing.
        let fake = serve(listener, vec![token(), on(line("GET", &id), status(404))]);
        let done = submitted.work(&base, Some(operation));
        assert_eq!(
            (done.outcome, done.error.as_ref().map(|e| e.code)),
            (worker::Outcome::Unknown, Some("cloud_outcome_unknown"))
        );
        fake.finish();
        assert_eq!(submitted.ops.journal(operation).unwrap(), journal);
        assert_eq!(submitted.step().outcome, StepOutcome::Uncertain {});
    }

    // ---------------------------------------- operation-bound creates

    const BOUND_OP: &str = "0123456789abcdef0123456789abcdef";
    const PRINCIPAL: &str = "11111111-2222-3333-4444-555555555555";

    fn bound_app() -> String {
        app(&aca::bound_app_name(BOUND_OP, "writer").unwrap())
    }

    /// The management token as IMDS issues it: a JWT naming our principal
    /// in its directory tenant.
    fn jwt_token() -> Step {
        jwt_with(
            json!({"oid": "99999999-0000-0000-0000-000000000000", "appid": PRINCIPAL, "tid": DIRECTORY}),
        )
    }

    fn jwt_with(claims: Value) -> Step {
        jwt_until(claims, 99_999_999_999)
    }

    fn jwt_until(claims: Value, expires: u64) -> Step {
        use base64::Engine;
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
        on(
            TOKEN,
            ok(
                json!({"access_token": format!("eyJhbGciOiJub25lIn0.{payload}.sig"),
                "expires_on": expires.to_string()}),
            ),
        )
    }

    // ------------------------------------- ITEM-010 identity association

    /// The management token's (fake) directory tenant.
    const DIRECTORY: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    /// A fake user-assigned identity a secret-bearing body declares.
    const MI_ID: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/mi-1";
    const MI_CLIENT: &str = "0a0a0a0a-1b1b-2c2c-3d3d-4e4e4e4e4e4e";
    const MI_PRINCIPAL: &str = "5f5f5f5f-6a6a-7b7b-8c8c-9d9d9d9d9d9d";

    /// The retained authorized identity: `MI_ID` and its client ID.
    fn mi() -> super::super::reader_inputs::Identity {
        super::super::reader_inputs::Identity {
            resource_id: MI_ID.into(),
            client_id: MI_CLIENT.into(),
        }
    }

    /// A body's declaration of exactly `MI_ID`.
    fn declared() -> Value {
        json!({"type": "UserAssigned", "userAssignedIdentities": {MI_ID: {}}})
    }

    /// The one pinned identity read.
    fn mi_line() -> String {
        format!("GET {MI_ID}?api-version=2023-01-31")
    }

    /// `MI_ID` as ARM answers it: a recased ID and server-filled fields.
    fn mi_found() -> Value {
        json!({
            "id": MI_ID.replace("resourceGroups", "resourcegroups"),
            "name": "mi-1",
            "type": "Microsoft.ManagedIdentity/userAssignedIdentities",
            "location": "westus2",
            "tags": {},
            "properties": {"clientId": MI_CLIENT, "principalId": MI_PRINCIPAL, "tenantId": DIRECTORY}
        })
    }

    fn observer_config() -> aca::evidence::providers::Observer {
        aca::evidence::providers::Observer {
            identity: mi(),
            resource_group: SCOPE.split_once("/providers/").unwrap().0.into(),
            staleness_bound: Duration::from_secs(10),
        }
    }

    fn observer_token(principal: &str) -> Step {
        let mut step = jwt_with(json!({"oid":principal, "tid":DIRECTORY, "appid":MI_CLIENT}));
        step.line = format!("{TOKEN}&client_id={MI_CLIENT}");
        step
    }

    fn observer_reads(base: &str) -> observer::Reads {
        observer::Reads::for_test(&observer_config(), &aca::evidence::tests::binding(), base)
            .unwrap()
    }

    #[test]
    fn observer_reads_require_the_bound_identity_and_stay_inside_its_group() {
        use aca::evidence::providers::ArmGet;
        let (listener, base) = bind();
        let app_id = aca::evidence::tests::binding().app().to_owned();
        let fake = serve(
            listener,
            vec![
                observer_token(MI_PRINCIPAL),
                on(mi_line(), ok(mi_found())),
                on(line("GET", &app_id), ok(json!({"id":app_id}))),
            ],
        );
        let reads = observer_reads(&base);
        let url = format!("{BASE}{app_id}?api-version={API_VERSION}");
        let get = |url: &str| reads.get(&Url::parse(url).unwrap());
        assert!(get(&url).is_err());
        let subject = reads.identity().unwrap();
        assert_eq!(subject.principal, MI_PRINCIPAL);
        assert_eq!(subject.directory_tenant, DIRECTORY);
        assert_eq!(subject.identity, mi());
        assert!(reads.attested_remaining_lease_for_test().is_none());
        for other in [
            url.replace("rg-1/", "rg-10/"),
            url.replace("contoso-reader?", "reader-b?"),
            url.replace("contoso-reader?", "contoso-reader/listSecrets?"),
            url.replace(
                "contoso-reader?",
                "contoso-reader/revisions/reader-b--v1/replicas?",
            ),
            url.replace(API_VERSION, "2022-04-01"),
            format!("{url}&api-version={API_VERSION}"),
            format!("{url}&$filter=other"),
            url.replace(BASE, "https://other.invalid"),
            url.replace(BASE, "http://management.azure.com"),
            url.replace(BASE, "https://other@management.azure.com"),
            format!("{url}#fragment"),
        ] {
            assert!(get(&other).is_err());
        }
        assert_eq!(get(&url).unwrap().0, 200);
        let seen = fake.finish();
        assert!(seen[0].header("authorization").is_none());
        for request in &seen[1..] {
            assert!(
                request
                    .header("authorization")
                    .unwrap()
                    .starts_with("Bearer ")
            );
            assert!(request.header("x-identity-header").is_none());
            assert!(request.body.is_empty());
        }
    }

    #[test]
    fn observer_requires_unambiguous_token_client_and_corroborated_directory() {
        use aca::evidence::providers::ArmGet;
        for claims in [
            json!({"oid":MI_PRINCIPAL, "tid":DIRECTORY}),
            json!({"oid":MI_PRINCIPAL, "tid":DIRECTORY, "appid":CLIENT_ID}),
            json!({"oid":MI_PRINCIPAL, "tid":DIRECTORY, "appid":MI_CLIENT, "azp":CLIENT_ID}),
            json!({"oid":MI_PRINCIPAL, "tid":DIRECTORY, "appid":MI_CLIENT, "AppId":CLIENT_ID}),
        ] {
            let (listener, base) = bind();
            let mut token = jwt_with(claims);
            token.line = format!("{TOKEN}&client_id={MI_CLIENT}");
            let fake = serve(listener, vec![token]);
            let reads = observer_reads(&base);
            assert_eq!(
                reads.identity().unwrap_err().code,
                "reader_evidence_unproven"
            );
            fake.finish();
        }
        let (listener, base) = bind();
        let mut mapping = mi_found();
        mapping["properties"]["tenantId"] = json!(CLIENT_ID);
        let fake = serve(
            listener,
            vec![observer_token(MI_PRINCIPAL), on(mi_line(), ok(mapping))],
        );
        let reads = observer_reads(&base);
        assert_eq!(
            reads.identity().unwrap_err().code,
            "reader_evidence_unproven"
        );
        fake.finish();
    }

    #[test]
    fn a_different_observer_mapping_or_refreshed_principal_prevents_inventory_reads() {
        use aca::evidence::providers::ArmGet;
        for drift in [false, true] {
            let (listener, base) = bind();
            let token = if drift {
                let expiry = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs()
                    + 120;
                let mut step = jwt_until(
                    json!({"oid":MI_PRINCIPAL, "tid":DIRECTORY, "appid":MI_CLIENT}),
                    expiry,
                );
                step.line = format!("{TOKEN}&client_id={MI_CLIENT}");
                step
            } else {
                observer_token(PRINCIPAL)
            };
            let mut script = vec![token, on(mi_line(), ok(mi_found()))];
            if drift {
                script.push(observer_token(PRINCIPAL));
            }
            let fake = serve(listener, script);
            let reads = observer_reads(&base);
            assert_eq!(reads.identity().is_ok(), drift);
            let url = Url::parse(&format!(
                "{BASE}{}?api-version={API_VERSION}",
                aca::evidence::tests::binding().app()
            ))
            .unwrap();
            assert_eq!(
                reads.get(&url).unwrap_err().code,
                "reader_evidence_unproven"
            );
            fake.finish();
        }
    }

    /// Every identity read that does not prove `mi()` mapped to a distinct
    /// principal in the token's directory tenant, each with its reason.
    fn unassociated() -> Vec<(&'static str, Step)> {
        let edited = |edit: &dyn Fn(&mut Value)| {
            let mut found = mi_found();
            edit(&mut found);
            ok(found)
        };
        let field = |name: &'static str, value: Value| {
            edited(&move |f: &mut Value| f["properties"][name] = value.clone())
        };
        let removed = |name: &'static str| {
            edited(&move |f: &mut Value| {
                f["properties"].as_object_mut().unwrap().remove(name);
            })
        };
        let other = "12121212-3434-5656-7878-909090909090";
        let duplicate =
            mi_found()
                .to_string()
                .replacen('{', &format!("{{\"id\":{},", json!(MI_ID)), 1);
        vec![
            ("absent", on(mi_line(), status(404))),
            ("forbidden", on(mi_line(), status(403))),
            ("server error", on(mi_line(), status(500))),
            ("no response", dropped(mi_line())),
            ("not json", on(mi_line(), reply(200, &[], "not json"))),
            ("ambiguous json", on(mi_line(), reply(200, &[], &duplicate))),
            (
                "ambiguous resource",
                on(mi_line(), edited(&|f| f["ID"] = json!("other"))),
            ),
            (
                "ambiguous properties",
                on(mi_line(), edited(&|f| f["Properties"] = json!({}))),
            ),
            (
                "ambiguous client",
                on(mi_line(), field("clientID", json!(other))),
            ),
            (
                "ambiguous principal",
                on(mi_line(), field("PrincipalId", json!(ACTUATOR))),
            ),
            (
                "ambiguous tenant",
                on(mi_line(), field("tenantID", json!(other))),
            ),
            (
                "nil principal",
                on(
                    mi_line(),
                    field("principalId", json!("00000000-0000-0000-0000-000000000000")),
                ),
            ),
            (
                "another identity",
                on(
                    mi_line(),
                    edited(&|f| f["id"] = json!(MI_ID.replace("mi-1", "mi-2"))),
                ),
            ),
            (
                "no id",
                on(
                    mi_line(),
                    edited(&|f| {
                        f.as_object_mut().unwrap().remove("id");
                    }),
                ),
            ),
            (
                "another type",
                on(
                    mi_line(),
                    edited(&|f| f["type"] = json!("Microsoft.App/containerApps")),
                ),
            ),
            (
                "no type",
                on(
                    mi_line(),
                    edited(&|f| {
                        f.as_object_mut().unwrap().remove("type");
                    }),
                ),
            ),
            (
                "no properties",
                on(
                    mi_line(),
                    edited(&|f| {
                        f.as_object_mut().unwrap().remove("properties");
                    }),
                ),
            ),
            (
                "another client",
                on(mi_line(), field("clientId", json!(other))),
            ),
            ("no client", on(mi_line(), removed("clientId"))),
            (
                "malformed client",
                on(mi_line(), field("clientId", json!("client"))),
            ),
            (
                "actuator principal",
                on(mi_line(), field("principalId", json!(ACTUATOR))),
            ),
            ("no principal", on(mi_line(), removed("principalId"))),
            (
                "null principal",
                on(mi_line(), field("principalId", Value::Null)),
            ),
            (
                "malformed principal",
                on(mi_line(), field("principalId", json!(&MI_PRINCIPAL[1..]))),
            ),
            (
                "another tenant",
                on(mi_line(), field("tenantId", json!(other))),
            ),
            ("no tenant", on(mi_line(), removed("tenantId"))),
            (
                "malformed tenant",
                on(mi_line(), field("tenantId", json!(format!("{DIRECTORY}0")))),
            ),
        ]
    }

    fn bound_adapter(base: &str, id: &str) -> ArmClient {
        adapter(base, mapped(id), None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
    }

    /// `found` at the bound app, created by `creator`.
    fn bound_found(id: &str, owner: Option<&str>, creator: &str) -> Value {
        let mut echo = found(IMAGE, owner);
        let name = id.rsplit('/').next().unwrap();
        echo["id"] = json!(id);
        echo["name"] = json!(name);
        echo["systemData"] = json!({"createdBy": creator, "createdByType": "Application", "lastModifiedBy": creator});
        echo
    }

    #[test]
    fn installed_writer_observes_the_declared_environment_before_ready() {
        use super::super::Served;
        let name = aca::bound_app_name(BOUND_OP, "writer").unwrap();
        let id = app(&name);
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let domain = "blue-1.westus2.azurecontainerapps.io";
        let fqdn = format!("{name}.internal.{domain}");
        let environment = json!({"id":env,"location":"West US 2","properties":{
            "defaultDomain":domain,"provisioningState":"Succeeded"
        }});
        let mut body = desired(IMAGE);
        body["properties"]["configuration"]["ingress"] =
            json!({"external":false,"allowInsecure":false,"transport":"http","targetPort":8080});
        let mut live = bound_found(&id, Some(OWNER), PRINCIPAL);
        live["properties"]["configuration"]["ingress"] =
            body["properties"]["configuration"]["ingress"].clone();
        live["properties"]["configuration"]["ingress"]["fqdn"] = json!(fqdn);
        let check = |environment: &Value, live: &Value, allowed| {
            let (listener, base) = bind();
            let fake = serve(
                listener,
                vec![
                    jwt_token(),
                    on(line("GET", &env), ok(environment.clone())),
                    on(line("GET", &id), ok(live.clone())),
                ],
            );
            let client = adapter(&base, vec![], None)
                .with_bound_creates(BOUND_OP)
                .unwrap();
            let sent = std::cell::Cell::new(false);
            let observed = Served::fetch(
                &id,
                |id| Ok(client.installed_writer(id, OWNER, &body)),
                |url| {
                    sent.set(true);
                    assert_eq!(url.host_str(), Some(fqdn.as_str()));
                    Ok(json!({"status":"ready","mode":"writer","epoch":1}))
                },
            );
            fake.finish();
            assert_eq!(sent.get(), allowed);
            assert_eq!(observed.is_ok(), allowed);
        };
        check(&environment, &live, true);
        let mut changed = environment.clone();
        changed["properties"]["defaultDomain"] = json!("blue-2.westus2.azurecontainerapps.io");
        check(&changed, &live, false);
        for (path, value) in [
            ("/location", json!("West US 3")),
            ("/properties/provisioningState", json!("Updating")),
            ("/properties/defaultDomain", Value::Null),
        ] {
            let mut changed = environment.clone();
            *changed.pointer_mut(path).unwrap() = value;
            check(&changed, &live, false);
        }
        let mut changed = environment.clone();
        changed["properties"]["DefaultDomain"] = json!(domain);
        check(&changed, &live, false);
        for (path, value) in [
            ("/systemData/createdBy", json!("another")),
            ("/properties/environmentId", json!(format!("{env}-other"))),
            ("/properties/configuration/ingress/external", json!(true)),
            (
                "/properties/configuration/ingress/allowInsecure",
                json!(true),
            ),
            (
                "/properties/configuration/ingress/fqdn",
                json!(format!("{name}.internal.other.example")),
            ),
        ] {
            let mut changed = live.clone();
            *changed.pointer_mut(path).unwrap() = value;
            check(&environment, &changed, false);
        }
        for domain in [
            "extra.blue-1.westus2.azurecontainerapps.io",
            "blue-1.westus2.example.org",
            "blue-1.eastus.azurecontainerapps.io",
        ] {
            let mut changed = environment.clone();
            changed["properties"]["defaultDomain"] = json!(domain);
            let mut echo = live.clone();
            echo["properties"]["configuration"]["ingress"]["fqdn"] =
                json!(format!("{name}.internal.{domain}"));
            check(&changed, &echo, false);
        }
    }

    #[test]
    fn internal_reader_origin_requires_matching_arm_environment_and_ingress() {
        let name = aca::bound_app_name(BOUND_OP, "reader").unwrap();
        let id = app(&name);
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let domain = "blue-1.westus2.azurecontainerapps.io";
        let fqdn = format!("{name}.internal.{domain}");
        let expected_env = json!({"location":"westus2","properties":{"defaultDomain":domain}});
        let environment = json!({"id":env,"location":"West US 2","properties":{
            "defaultDomain":domain,"provisioningState":"Succeeded"
        }});
        let mut body = desired(IMAGE);
        body["properties"]["configuration"]["ingress"] =
            json!({"external":false,"allowInsecure":false,"targetPort":8080});
        let mut live = bound_found(&id, Some(OWNER), PRINCIPAL);
        live["properties"]["configuration"]["ingress"] =
            body["properties"]["configuration"]["ingress"].clone();
        live["properties"]["configuration"]["ingress"]["fqdn"] = json!(fqdn);
        let check = |environment: &Value, live: &Value| {
            let (listener, base) = bind();
            let fake = serve(
                listener,
                vec![
                    jwt_token(),
                    on(line("GET", &env), ok(environment.clone())),
                    on(line("GET", &id), ok(live.clone())),
                ],
            );
            let arm = adapter(
                &base,
                vec![
                    (id.clone(), body.clone()),
                    (env.clone(), expected_env.clone()),
                ],
                None,
            )
            .with_bound_creates(BOUND_OP)
            .unwrap();
            assert_eq!(arm.probe_origin(&id, OWNER, &"0".repeat(64)), None);
            let origin = arm.probe_origin(&id, OWNER, &digest::config_digest(&body));
            assert_eq!(fake.finish().len(), 3);
            origin
        };
        assert_eq!(check(&environment, &live), Some(format!("https://{fqdn}")));
        let mut defaults = live.clone();
        let ingress = &mut defaults["properties"]["configuration"]["ingress"];
        ingress["transport"] = json!("Auto");
        ingress["additionalPortMappings"] = json!([]);
        ingress["exposedPort"] = json!(0);
        assert_eq!(
            check(&environment, &defaults),
            Some(format!("https://{fqdn}"))
        );
        for (key, value) in [
            ("transport", json!("tcp")),
            ("transport", json!(false)),
            ("Transport", json!("auto")),
            ("exposedPort", json!(9000)),
            (
                "additionalPortMappings",
                json!([{"targetPort":9000,"exposedPort":9000,"external":true}]),
            ),
            ("additionalPortMappings", json!({})),
        ] {
            let mut changed = defaults.clone();
            changed["properties"]["configuration"]["ingress"][key] = value;
            assert_eq!(check(&environment, &changed), None, "{key}");
        }
        let mut mounted = live.clone();
        mounted["properties"]["template"]["volumes"] = json!([{"name":"unapproved"}]);
        assert_eq!(check(&environment, &mounted), None);
        let mut foreign = environment.clone();
        foreign["tags"] = json!({"vlite-tenant":"vlite-tenant:another"});
        assert_eq!(check(&foreign, &live), None);
        for (path, value) in [
            ("/id", json!(app("other"))),
            ("/systemData/createdBy", json!("foreign")),
            ("/properties/environmentId", json!(format!("{env}-other"))),
            ("/properties/configuration/ingress/external", json!(true)),
            (
                "/properties/configuration/ingress/allowInsecure",
                json!(true),
            ),
            ("/properties/configuration/ingress/fqdn", Value::Null),
            (
                "/properties/configuration/ingress/fqdn",
                json!(format!("other.internal.{domain}")),
            ),
            (
                "/properties/configuration/ingress/fqdn",
                json!(fqdn.replace("blue-1", "blue-2")),
            ),
        ] {
            let mut changed = live.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert_eq!(check(&environment, &changed), None, "{path}");
        }
        let mut ambiguous = live.clone();
        ambiguous["properties"]["configuration"]["ingress"]["FQDN"] = json!(fqdn);
        assert_eq!(check(&environment, &ambiguous), None);
        let mut conflicting = live.clone();
        conflicting["properties"]["managedEnvironmentId"] = json!(format!("{env}-other"));
        assert_eq!(check(&environment, &conflicting), None);
        let mut changed = environment;
        changed["properties"]["defaultDomain"] = json!("blue-2.westus2.azurecontainerapps.io");
        assert_eq!(check(&changed, &live), None);
        changed["properties"]["defaultDomain"] = json!(domain);
        changed["properties"]["ProvisioningState"] = json!("Failed");
        assert_eq!(check(&changed, &live), None);
    }

    #[test]
    fn bound_app_names_are_deterministic_valid_and_operation_specific() {
        let name = aca::bound_app_name(BOUND_OP, "writer").unwrap();
        assert_eq!(
            Some(&name),
            aca::bound_app_name(BOUND_OP, "writer").as_ref()
        );
        assert!(name.starts_with("writer-") && name.len() == "writer-".len() + 16);
        assert!(aca::is_bound_app_name(BOUND_OP, &name));
        let other = "fedcba9876543210fedcba9876543210";
        assert_ne!(aca::bound_app_name(other, "writer").unwrap(), name);
        assert!(!aca::is_bound_app_name(other, &name));
        assert_ne!(aca::bound_app_name(BOUND_OP, "reader-1").unwrap(), name);
        let longest = aca::bound_app_name(BOUND_OP, "abcdefghijklmno").unwrap();
        assert_eq!(longest.len(), 32);
        for label in [
            "",
            "Writer",
            "1writer",
            "writer-",
            "w--r",
            "abcdefghijklmnop",
            "w_r",
        ] {
            assert_eq!(aca::bound_app_name(BOUND_OP, label), None, "{label}");
        }
        assert_eq!(aca::bound_app_name("not-an-operation", "writer"), None);
        assert_eq!(
            aca::bound_app_name(&BOUND_OP.to_ascii_uppercase(), "writer"),
            None
        );
        for name in [
            "writer",
            "app-1",
            &name.to_ascii_uppercase(),
            &format!("{name}0"),
        ] {
            assert!(!aca::is_bound_app_name(BOUND_OP, name), "{name}");
        }
    }

    /// Only an adapter bound to an operation dispatches new creates, and
    /// then only at that operation's bound names; every other refusal stays.
    #[test]
    fn bound_creates_admit_only_the_operations_own_names() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = app("app-1");
        assert!(!adapter(&base, mapped(&id), None).dispatches_new_creates());
        for op in ["", "xyz", &BOUND_OP.to_ascii_uppercase()] {
            assert!(
                adapter(&base, mapped(&id), None)
                    .with_bound_creates(op)
                    .is_err()
            );
        }
        let arm = bound_adapter(&base, &id);
        assert!(arm.dispatches_new_creates());
        assert!(!arm.dispatches_new_updates());
        assert!(!arm.dispatches_new_deletes());
        assert!(!arm.dispatches_new_stops());
        assert_eq!(
            arm.begin(&call(&id, create())),
            Err(refused("create_name_unbound"))
        );
        let bound = bound_app();
        let arm = bound_adapter(&base, &bound);
        let other = Verb::Put {
            config_digest: digest::config_digest(&desired("example.azurecr.io/other:2")),
        };
        assert_eq!(
            arm.begin(&call(&bound, other)),
            Err(refused("config_digest_mismatch"))
        );
        assert_eq!(
            arm.begin(&call(&bound, update())),
            Err(refused("update_fence_unproven"))
        );
        assert_eq!(
            arm.begin(&call(&bound, Verb::Delete)),
            Err(refused("delete_fence_unproven"))
        );
        assert_eq!(
            arm.begin(&call(&bound, Verb::Stop)),
            Err(refused("stop_fence_unproven"))
        );
        let foreign = aca::bound_app_name("fedcba9876543210fedcba9876543210", "writer").unwrap();
        let foreign = app(&foreign);
        let arm = bound_adapter(&base, &foreign);
        assert_eq!(
            arm.begin(&call(&foreign, create())),
            Err(refused("create_name_unbound"))
        );
        // A reserved owner tag in the body still refuses before any request.
        let mut body = desired(IMAGE);
        body["tags"]["VLITE-TENANT"] = json!("someone");
        let arm = adapter(&base, vec![(bound.clone(), body.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap();
        let tagged_call = call(
            &bound,
            Verb::Put {
                config_digest: digest::config_digest(&body),
            },
        );
        assert_eq!(arm.begin(&tagged_call), Err(refused("owner_tag_reserved")));
        assert!(fake.finish().is_empty());
    }

    /// One PUT of exactly the tagged profile body; the handle monitors the
    /// async operation and falls back to the resource readback.
    #[test]
    fn a_bound_create_sends_one_tagged_put_and_returns_a_pollable_handle() {
        let (listener, base) = bind();
        let id = bound_app();
        let monitor = format!("{base}/subscriptions/x/operations/op-1?api-version={API_VERSION}");
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[("azure-asyncoperation", &monitor)],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ),
            ],
        );
        let arm = bound_adapter(&base, &id);
        let handle = arm.begin(&call(&id, create())).unwrap();
        assert_eq!(handle, v1(format!("async:{monitor} resource:{id}")));
        let seen = fake.finish();
        let put = &seen[1];
        assert!(
            put.header("authorization")
                .unwrap()
                .starts_with("Bearer eyJ")
        );
        assert_eq!(put.header("content-type"), Some("application/json"));
        assert_eq!(put.header("if-match"), None);
        let sent: Value = serde_json::from_slice(&put.body).unwrap();
        let expected: Value =
            serde_json::from_slice(&tagged(&desired(IMAGE), OWNER).unwrap()).unwrap();
        assert_eq!(sent, expected);
        assert_eq!(sent["tags"]["vlite-tenant"], json!(OWNER));
    }

    const READER_TOKEN: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

    /// A reader body at generation 3 whose container takes its token from
    /// the secret `reader-token`, declaring exactly the identity `mi()`.
    fn reader_body() -> Value {
        let mut body = delivered(desired(IMAGE), 3);
        body["properties"]["template"]["containers"][0]["env"] =
            json!([{"name": "VLITE_AUTH_TOKEN", "secretRef": "reader-token"}]);
        body["identity"] = declared();
        body
    }

    fn reader_files() -> Vec<super::super::reader_inputs::SecretFile> {
        aca::READER_PROJECTIONS
            .iter()
            .map(|(prefix, path)| {
                let bytes = format!("{{\"file\":\"{path}\"}}").into_bytes();
                super::super::reader_inputs::SecretFile {
                    name: format!("{prefix}-g3"),
                    path: (*path).to_owned(),
                    sha256: super::super::sha256_hex(&bytes),
                    bytes,
                }
            })
            .collect()
    }

    /// The bound reader adapter with a token source answering `token`.
    fn reader_adapter(base: &str, id: &str, token: Option<&'static str>) -> ArmClient {
        let mut arm = adapter(base, vec![(id.to_owned(), reader_body())], None);
        arm.reader_tokens = token.map(|token| -> ReaderTokens {
            Arc::new(move |request| {
                assert_eq!(request.tenant, "t-1");
                assert!(request.key_ref.is_none());
                Ok(ReaderCredentials {
                    token: super::super::seed::custody::reader_token::ReaderToken::for_test(token),
                    database: None,
                })
            })
        });
        arm.with_bound_creates(BOUND_OP).unwrap()
    }

    fn reader_create() -> Verb {
        Verb::Put {
            config_digest: digest::config_digest(&reader_body()),
        }
    }

    #[test]
    fn reader_readback_polls_an_exact_update_without_staging_or_dispatch() {
        let (listener, base) = bind();
        let id = app("app-1");
        let body = reader_body();
        let digest = digest::config_digest(&body);
        let mut live = found(IMAGE, Some(OWNER));
        live["properties"]["template"] = body["properties"]["template"].clone();
        live["identity"] = body["identity"].clone();
        let fake = serve(listener, vec![token(), on(line("GET", &id), ok(live))]);
        let mut arm = ArmClient::reader_at(
            &base,
            BTreeMap::from([(id.clone(), body)]),
            IdentitySource::Platform {
                endpoint: format!("{base}/msi/token"),
                header: "hdr-secret".into(),
            },
            None,
            None,
            true,
        )
        .unwrap();
        TestClock::install(&mut arm, START);
        assert_eq!(
            arm.stage_reader_secrets(&id, "t-1", "reader-token", &reader_files(), &mi(), &|| Ok(
                None
            ))
            .unwrap_err()
            .code,
            "reader_secret_source_unproven"
        );
        assert_eq!(
            arm.begin(&call(&id, reader_create())),
            Err(refused("create_primitive_unproven"))
        );
        assert_eq!(
            arm.begin(&call(
                &id,
                Verb::Update {
                    config_digest: digest.clone()
                }
            )),
            Err(refused("update_fence_unproven"))
        );
        assert_eq!(
            arm.poll(&v1(format!("update:{id}@{}", "0".repeat(64)))),
            Err(ArmError::Unknown)
        );
        assert_eq!(
            arm.poll(&v1(format!("update:{id}@{digest}"))),
            Ok(Poll::Succeeded)
        );
        assert_eq!(fake.finish().len(), 2);
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_writer_inventory(
        operation: &str,
        provenance: &KeyProvenance,
        fqdn: &str,
        app: &Value,
        revisions: &[(bool, u64, &Value)],
        storage: Option<&Value>,
    ) -> Result<Option<Observed>, ArmError> {
        let id = app["id"].as_str().unwrap();
        let (_, name) = resource_id::parse(id).unwrap();
        let mut found = app.clone();
        found["systemData"] = json!({"createdBy": PRINCIPAL, "createdByType": "Application"});
        found["properties"]["provisioningState"] = json!("Succeeded");
        let mut steps = vec![jwt_token(), on(line("GET", id), ok(found))];
        if !revisions.is_empty() {
            let entries = revisions
                .iter()
                .enumerate()
                .map(|(i, (active, replicas, template))| {
                    json!({
                        "name": format!("{name}--local{i}"),
                        "properties": {"active": active, "replicas": replicas, "template": template}
                    })
                })
                .collect();
            steps.push(on(
                line("GET", &format!("{id}/revisions")),
                page(entries, None),
            ));
        }
        if let Some(child) = storage {
            steps.push(on(
                line("GET", child["id"].as_str().unwrap()),
                ok(child.clone()),
            ));
        }
        let (listener, base) = bind();
        let fake = serve(listener, steps);
        let client = adapter(&base, vec![], None)
            .with_bound_creates(operation)
            .unwrap();
        let result = client.read_against(id, Some((provenance, fqdn)));
        fake.finish();
        result
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_successor_inventory(
        intent: &Intent,
        desired: &Value,
        found: &Value,
        revisions: Vec<Value>,
    ) -> Option<Observed> {
        let id = found["id"].as_str().unwrap();
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("GET", &format!("{id}/revisions")),
                    page(revisions, None),
                ),
            ],
        );
        let client = adapter(&base, vec![], None)
            .with_bound_creates(&intent.operation_id)
            .unwrap();
        let result = client.successor_inventory(id, desired, found);
        fake.finish();
        result
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_successor_replica(
        id: &str,
        desired: &Value,
        inventory: &Observed,
        name: &str,
        restarted: bool,
    ) -> Option<RunningReplica> {
        let Revisions::Complete(revisions) = &inventory.revisions else {
            panic!("expected complete writer readback")
        };
        let path = format!("{id}/revisions/{}/replicas", revisions[0].name);
        let container = desired["properties"]["template"]["containers"][0]["name"].as_str()?;
        let mut item = RunningReplica::sample(&path, name, container);
        if restarted {
            item["properties"]["containers"][0]["containerId"] = json!("containerd://restarted");
        }
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &path), page(vec![item], None))],
        );
        let result = adapter(&base, vec![], None).successor_replica(id, desired, inventory);
        fake.finish();
        result
    }

    #[test]
    fn successor_checks_the_actual_container_and_refuses_incomplete_or_draining_inventory() {
        let id = app("app-1");
        let path = format!("{id}/revisions/app-1--current/replicas");
        let old = format!("{id}/revisions/app-1--old/replicas");
        let ready = RunningReplica::sample(&path, "writer-1", "vlite");
        let mut starting = ready.clone();
        starting["properties"]["containers"][0]["ready"] = json!(false);
        let check = |response: String, previous: Option<Value>| {
            let mut steps = vec![jwt_token(), on(line("GET", &path), response)];
            let current = Revision {
                name: "app-1--current".into(),
                active: true,
                config_digest: digest::config_digest(&desired(IMAGE)),
            };
            let mut revisions = vec![current.clone()];
            if let Some(items) = previous {
                steps.push(on(line("GET", &old), ok(items)));
                revisions.push(Revision {
                    name: "app-1--old".into(),
                    active: false,
                    ..current.clone()
                });
            }
            let observed = Observed {
                owner: Some(OWNER.into()),
                config_digest: current.config_digest,
                succeeded: true,
                revisions: Revisions::Complete(revisions),
                mounts: false,
            };
            let (listener, base) = bind();
            let fake = serve(listener, steps);
            let result =
                adapter(&base, vec![], None).successor_replica(&id, &desired(IMAGE), &observed);
            fake.finish();
            result
        };
        for response in [
            page(vec![], None),
            page(vec![starting], None),
            page(vec![ready.clone(), ready.clone()], None),
            page(vec![ready.clone()], Some("another-page")),
            status(403),
        ] {
            assert!(check(response, None).is_none());
        }
        let current = page(vec![ready], None);
        let draining = RunningReplica::sample(&old, "old-1", "vlite");
        assert!(check(current.clone(), Some(json!({"value":[draining]}))).is_none());
        assert_eq!(
            check(current, Some(json!({"value":[]}))).unwrap().name,
            "writer-1"
        );
    }

    /// ITEM-010: the simulated environment of a successor binding
    /// ([`super::super::worker::successor_delivery`]) at the loopback
    /// `base`: its identity endpoint, and, with a `group`, isolation evidence
    /// of that resource group held by the token's actuator.
    #[cfg(target_os = "linux")]
    fn simulated(
        base: &str,
        group: Option<&str>,
        workload: &str,
    ) -> super::super::worker::Simulated {
        let isolation = group.map(|group| super::super::aca::isolation::Isolated {
            resource_group: format!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/{group}"
            ),
            actuator_object_id: ACTUATOR.into(),
            workload_identities: [workload.to_ascii_lowercase()].into(),
            digest: "d".repeat(64),
        });
        super::super::worker::Simulated {
            base: base.into(),
            identity: (format!("{base}/msi/token"), "hdr-secret".into()),
            isolation,
        }
    }

    /// The token request of the controller [`CLIENT_ID`].
    #[cfg(target_os = "linux")]
    fn controller_jwt() -> Step {
        let mut step = jwt_token();
        step.line = format!("{TOKEN}&client_id={CLIENT_ID}");
        step
    }

    /// ITEM-010 connected rehearsal: `run` gets a simulated environment
    /// (isolation evidence of `rg-1`) and the controller client ID, and must
    /// bind the production successor delivery of `intent`'s operation
    /// through it, to `plan`'s successor body. With no `found` app, exactly
    /// the controller's JWT, the app's absent read, the identity read of
    /// `identity`, two compute checks and one PUT are scripted. The response
    /// may be dropped after reading that PUT; the parsed body is returned.
    /// With `found`, only the JWT and its read as
    /// created by our identity; `None` is returned.
    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_successor_attempt(
        intent: &Intent,
        plan: &Value,
        identity: &super::super::reader_inputs::Identity,
        found: Option<&Value>,
        lose_reply: bool,
        run: impl FnOnce(&super::super::worker::Simulated, &str),
    ) -> Option<Value> {
        let id = plan["app_resource_id"].as_str().unwrap();
        let body = &plan["body"];
        let owner = format!("{OWNER_TAG}:{}", intent.tenant_id);
        let created = |app: &Value| {
            let mut app = app.clone();
            app["id"] = json!(id);
            app["name"] = json!(id.rsplit('/').next().unwrap());
            app["systemData"] = json!({"createdBy": PRINCIPAL, "createdByType": "Application"});
            app["properties"]["provisioningState"] = json!("Succeeded");
            app
        };
        let mut steps = vec![controller_jwt()];
        match found {
            Some(app) => steps.push(on(line("GET", id), ok(created(app)))),
            None => {
                let echo: Value = serde_json::from_slice(&tagged(body, &owner).unwrap()).unwrap();
                let usage = || {
                    let env = body["properties"]["managedEnvironmentId"].as_str().unwrap();
                    on(
                        line("GET", &format!("{env}/usages")),
                        ok(json!({"value":[{
                            "name":{"value":"ManagedEnvironmentConsumptionCores"},
                            "currentValue":4,"limit":5
                        }]})),
                    )
                };
                steps.extend([
                    on(line("GET", id), status(404)),
                    on(
                        format!("GET {}?api-version=2023-01-31", identity.resource_id),
                        ok(json!({
                            "id": identity.resource_id,
                            "type": "Microsoft.ManagedIdentity/userAssignedIdentities",
                            "properties": {"clientId": identity.client_id,
                                "principalId": MI_PRINCIPAL, "tenantId": DIRECTORY},
                        })),
                    ),
                    usage(),
                    usage(),
                    if lose_reply {
                        dropped(line("PUT", id))
                    } else {
                        on(
                            line("PUT", id),
                            reply(201, &[], &created(&echo).to_string()),
                        )
                    },
                ]);
            }
        }
        let (listener, base) = bind();
        let fake = serve(listener, steps);
        run(
            &simulated(&base, Some("rg-1"), &identity.resource_id),
            CLIENT_ID,
        );
        let seen = fake.finish();
        let mut puts = seen.iter().filter(|r| r.line == line("PUT", id));
        let sent = puts
            .next()
            .map(|request| serde_json::from_slice(&request.body).unwrap());
        assert_eq!(sent.is_some(), found.is_none());
        assert!(puts.next().is_none());
        sent
    }

    /// ITEM-010: `run` gets a simulated environment whose endpoints must
    /// never be reached, with `group`'s isolation evidence (none without
    /// one), and the controller client ID; asserts nothing was requested.
    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn refuse_successor_attempt(
        group: Option<&str>,
        workload: &str,
        run: impl FnOnce(&super::super::worker::Simulated, &str),
    ) {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        run(&simulated(&base, group, workload), CLIENT_ID);
        assert!(fake.finish().is_empty());
    }

    #[cfg(target_os = "linux")]
    fn successor_intent(id: &str) -> Intent {
        Intent {
            schema: "vlite.tenant-operation/1".into(),
            operation_id: BOUND_OP.into(),
            principal: "admin".into(),
            idempotency_key_digest: "0".repeat(64),
            request_digest: "2".repeat(64),
            tenant_id: OWNER.rsplit(':').next().unwrap().into(),
            payload: Payload::Create {
                name: "contoso".into(),
                max_vectors: None,
                writer_profile: "a".repeat(64),
                initialization: "b".repeat(64),
                resources: vec![id.to_owned()],
                secret_versions: vec![],
                archive_target: None,
            },
            contents: vec![],
            created_unix_ms: 1_000,
        }
    }

    /// The successor gate ([`ArmClient::successor_of`]) at `simulated`,
    /// bound as [`super::super::worker::successor_delivery`] binds it inside
    /// a proven boundary, pinned to `files`, served to `deliver`. Only the
    /// connected first-writer rehearsal can reach the reviewed entry point.
    #[cfg(target_os = "linux")]
    fn successor_transport<T>(
        simulated: &super::super::worker::Simulated,
        controller: &str,
        body: &Value,
        files: &[super::super::seed::custody::runtime::FileProjection; 6],
        deliver: impl FnOnce(&KeyDelivery<'_>) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let client = ArmClient::successor_of(
            &simulated.base,
            BOUND_OP,
            &bound_app(),
            body,
            simulated.identity(),
            Some(controller.to_owned()),
            true,
        )?;
        let client = client.with_bound_creates(BOUND_OP)?.with_actuator(ACTUATOR);
        let mut delivery = client.key_delivery(OWNER)?;
        delivery.bind_successor(files)?;
        deliver(&delivery)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_successor_recording_scripts_one_put_or_only_the_creator_read() {
        use super::super::seed::custody::delivery::Transport;
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let id = bound_app();
        let plan = json!({"app_resource_id": id, "body": body});
        let intent = successor_intent(&id);
        let expected = successor_put(&body, successor_secrets(&key, &files));
        let created =
            record_successor_attempt(&intent, &plan, &mi(), None, false, |env, controller| {
                successor_transport(env, controller, &body, &files, |transport| {
                    transport.send(key_request(Method::GET, &id, None), None)?;
                    transport.associate(key_request(Method::GET, &id, None).url(), &mi())?;
                    let usage = || {
                        let env = body["properties"]["managedEnvironmentId"].as_str().unwrap();
                        transport.arm.environment_usages(env).unwrap();
                        Ok(())
                    };
                    usage()?;
                    let reply = transport
                        .send(key_request(Method::PUT, &id, Some(&expected)), Some(&usage))?;
                    assert_eq!(reply.status, 201);
                    Ok(())
                })
                .unwrap();
            });
        assert_eq!(created, Some(expected));
        let found = bound_found(&id, Some(OWNER), PRINCIPAL);
        let resumed = record_successor_attempt(
            &intent,
            &plan,
            &mi(),
            Some(&found),
            false,
            |env, controller| {
                successor_transport(env, controller, &body, &files, |transport| {
                    let reply = transport.send(key_request(Method::GET, &id, None), None)?;
                    assert_eq!(reply.status, 200);
                    Ok(())
                })
                .unwrap();
            },
        );
        assert_eq!(resumed, None);
    }

    /// ITEM-010: the successor transport sends no request at all for any
    /// body but the exact successor's (whose volumes `aca::reader_delivery`
    /// itself refuses as a malformed reader layout), or for other files.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_successor_transport_refuses_other_bodies_and_files_before_any_request() {
        let files = successor_files();
        let (body, _) = successor_body(&files);
        assert!(aca::reader_delivery(&body).is_err());
        let unserved =
            |_: &KeyDelivery<'_>| -> Result<(), ApiError> { panic!("no transport may be served") };
        let code =
            |body: &Value, files: &[super::super::seed::custody::runtime::FileProjection; 6]| {
                let mut code = None;
                refuse_successor_attempt(Some("rg-1"), MI_ID, |env, controller| {
                    code = Some(
                        successor_transport(env, controller, body, files, unserved)
                            .unwrap_err()
                            .code,
                    );
                });
                code.unwrap()
            };
        let mut other = body.clone();
        other["properties"]["template"]["volumes"][2]["secrets"][0]["path"] = json!("other.json");
        assert_eq!(code(&other, &files), "reader_secret_source_unproven");
        let mut extra = body.clone();
        extra["properties"]["template"]["volumes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "extra", "storageType": "Secret"}));
        assert_eq!(code(&extra, &files), "reader_secret_source_unproven");
        let mut swapped = successor_files();
        swapped.swap(0, 1);
        assert_eq!(code(&body, &swapped), "writer_key_delivery_refused");
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_writer_origin(
        intent: &Intent,
        desired: &Value,
        app: &Value,
        domain: &str,
    ) -> Option<Value> {
        let id = app["id"].as_str().unwrap();
        let env = ArmClient::app_environment(desired).unwrap();
        let environment = json!({"id": env, "location": "West US 2", "properties": {
            "provisioningState": "Succeeded", "defaultDomain": domain
        }});
        let mut found = app.clone();
        found["systemData"] = json!({"createdBy": PRINCIPAL, "createdByType": "Application"});
        found["properties"]["provisioningState"] = json!("Succeeded");
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(line("GET", env), ok(environment)),
                on(line("GET", id), ok(found)),
            ],
        );
        let client = adapter(&base, vec![], None)
            .with_bound_creates(&intent.operation_id)
            .unwrap();
        let owner = format!("{OWNER_TAG}:{}", intent.tenant_id);
        let result = client.installed_writer(id, &owner, desired);
        fake.finish();
        result
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) enum ReaderAttempt {
        Refused,
        Withdraw(Box<dyn FnOnce() + Send>),
        Create(ReaderTokens),
        Resume { eligible: bool },
    }

    /// Separate observer endpoint. Only this offline fixture records a
    /// synthetic lease; the transport itself cannot return leased evidence.
    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_reader_fleet(
        request: &aca::evidence::Request,
        desired: &Value,
        deployed: &Value,
        names: &[&str],
    ) -> Result<aca::evidence::Read<aca::evidence::PlatformFleet>, ApiError> {
        use super::super::reader_inputs::Identity;
        use aca::evidence::{FleetReadSource, providers::ArmFleet, tests::recorded};
        const OBSERVER: &str = "eeeeeeee-1111-2222-3333-ffffffffffff";
        let observer = observer_config();
        let group = &observer.resource_group;
        let binding = &request.binding;
        let id = binding.app();
        let reader = binding.identity();
        let revision = format!("{}--local", id.rsplit('/').next().unwrap());
        let replicas = format!("{id}/revisions/{revision}/replicas");
        let container = desired["properties"]["template"]["containers"][0]["name"]
            .as_str()
            .unwrap();
        let listed: Vec<_> = names
            .iter()
            .map(|name| RunningReplica::sample(&replicas, name, container))
            .collect();
        let mut mapping = mi_found();
        mapping["properties"]["principalId"] = json!(OBSERVER);
        let mut app = deployed.clone();
        assert!(!aca::secret_drift(Some(desired), &app));
        app["id"] = json!(id);
        app["etag"] = json!("\"installed-v1\"");
        app["identity"]["userAssignedIdentities"][&reader.resource_id] =
            json!({"clientId":reader.client_id, "principalId":MI_PRINCIPAL});
        let role = "/subscriptions/00000000-0000-0000-0000-000000000000/providers/Microsoft.Authorization/roleDefinitions/acdd72a7-3385-48ef-bd42-f606fba81ae7";
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                observer_token(OBSERVER),
                on(mi_line(), ok(mapping)),
                on(
                    format!(
                        "GET {group}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=principalId%20eq%20%27{OBSERVER}%27"
                    ),
                    ok(json!({"value":[{"properties":{
                        "scope":group, "roleDefinitionId":role, "principalType":"ServicePrincipal", "principalId":OBSERVER
                    }}]})),
                ),
                on(line("GET", id), ok(app.clone())),
                on(
                    format!("GET {}?api-version=2023-01-31", reader.resource_id),
                    ok(json!({
                        "id":reader.resource_id, "type":"Microsoft.ManagedIdentity/userAssignedIdentities",
                        "properties":{"clientId":reader.client_id, "principalId":MI_PRINCIPAL, "tenantId":DIRECTORY}
                    })),
                ),
                on(
                    line("GET", &format!("{id}/revisions")),
                    ok(json!({"value":[{
                        "id":format!("{id}/revisions/{revision}"), "type":"Microsoft.App/containerApps/revisions", "name":revision,
                        "properties":{"active":true, "replicas":listed.len(), "template":app["properties"]["template"]}
                    }]})),
                ),
                on(line("GET", &replicas), ok(json!({"value":listed}))),
            ],
        );
        let reads = observer::Reads::for_test(&observer, binding, &base).unwrap();
        let source = ArmFleet {
            actuators: vec![Identity {
                resource_id: format!(
                    "{group}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/actuator"
                ),
                client_id: PRINCIPAL.into(),
            }],
            arm: &reads,
            observer,
            desired: desired.clone(),
        };
        assert_eq!(
            source.read_fleet(request).err().unwrap().code,
            "reader_evidence_unproven"
        );
        let result = source.inspect(binding);
        fake.finish();
        let (fleet, version) = result?;
        let mut read = recorded(request, fleet);
        read.version = version;
        Ok(read)
    }

    #[cfg(target_os = "linux")]
    fn reader_inventory(resolved: &super::super::reader_inputs::Resolved) -> (Value, Value) {
        let id = &resolved.reader.resource;
        let env = &resolved.environment_id;
        let bodies = resolved.profile.bodies();
        let mut environment = bodies[env].clone();
        environment["id"] = json!(env);
        environment["properties"]["provisioningState"] = json!("Succeeded");
        let name = id.rsplit('/').next().unwrap();
        let owner = format!("{}:{}", aca::OWNER_TAG, resolved.tenant_id);
        let mut app: Value = serde_json::from_slice(&tagged(&bodies[id], &owner).unwrap()).unwrap();
        app["id"] = json!(id);
        app["name"] = json!(name);
        app["systemData"] = json!({"createdBy": PRINCIPAL, "createdByType": "Application"});
        app["properties"]["provisioningState"] = json!("Succeeded");
        let config = &mut app["properties"]["configuration"];
        config["ingress"]["fqdn"] = json!(format!(
            "{name}.internal.blue-1.westus2.azurecontainerapps.io"
        ));
        config["secrets"] = Value::Array(
            aca::reader_secret_names(&bodies[id])
                .unwrap()
                .into_iter()
                .map(|name| json!({"name": name}))
                .collect(),
        );
        (environment, app)
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_reader_origins<T>(
        resolved: &super::super::reader_inputs::Resolved,
        checks: usize,
        moved: bool,
        mut before_last: Option<Box<dyn FnOnce() + Send>>,
        run: impl FnOnce(&ArmClient) -> T,
    ) -> T {
        let (environment, mut app) = reader_inventory(resolved);
        let mut steps = Vec::new();
        for index in 0..checks {
            if index == 0 {
                steps.push(jwt_token());
            }
            steps.push(on(
                line("GET", &resolved.environment_id),
                ok(environment.clone()),
            ));
            if moved && index + 1 == checks {
                app["properties"]["configuration"]["ingress"]["external"] = json!(true);
            }
            let mut read = on(line("GET", &resolved.reader.resource), ok(app.clone()));
            if index + 1 == checks {
                read.before_reply = before_last.take();
            }
            steps.push(read);
        }
        let (listener, base) = bind();
        let fake = serve(listener, steps);
        let client = ArmClient::reader_at(
            &base,
            resolved.profile.bodies().clone(),
            IdentitySource::Platform {
                endpoint: format!("{base}/msi/token"),
                header: "hdr-secret".into(),
            },
            None,
            None,
            true,
        )
        .unwrap();
        let result = run(&client);
        fake.finish();
        result
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn record_reader_attempt(
        operation: &str,
        resolved: &super::super::reader_inputs::Resolved,
        attempt: ReaderAttempt,
        run: impl FnOnce(&super::super::worker::Adapter<'_>),
    ) -> Option<Value> {
        let (listener, base) = bind();
        let id = &resolved.reader.resource;
        let env = &resolved.environment_id;
        let bodies = resolved.profile.bodies();
        let (environment, app) = reader_inventory(resolved);
        let creator = resolved
            .reader_create_operation
            .as_deref()
            .unwrap_or(operation);
        let scale = creator != operation;
        let name = aca::bound_app_name(creator, "reader").unwrap();
        assert_eq!(app["name"], name);
        let get_env = || on(line("GET", env), ok(environment.clone()));
        let get_app = || on(line("GET", id), ok(app.clone()));
        let resume = matches!(attempt, ReaderAttempt::Resume { .. });
        assert!(!scale || resume);
        let count = if resume { 2 } else { 1 };
        let revisions = || {
            on(
                line("GET", &format!("{id}/revisions")),
                ok(json!({"value": [{
                    "name": format!("{name}--local"),
                    "properties": {"active": true, "replicas": count, "template": app["properties"]["template"]}
                }]})),
            )
        };
        // The first observation cannot yet see a running reader. On resume
        // the settled create must not send the credentials a second time.
        let mut steps = vec![jwt_token()];
        let create = matches!(attempt, ReaderAttempt::Create(_));
        let eligible = matches!(attempt, ReaderAttempt::Resume { eligible: true });
        let mut source: ReaderTokens =
            Arc::new(|_| panic!("unexpected reader credential acquisition"));
        if !resume {
            let identity = json!({
                "id": resolved.identity.resource_id,
                "type": "Microsoft.ManagedIdentity/userAssignedIdentities",
                "properties": {
                    "clientId": resolved.identity.client_id,
                    "principalId": MI_PRINCIPAL,
                    "tenantId": DIRECTORY,
                },
            });
            let mut read = on(
                format!(
                    "GET {}?api-version=2023-01-31",
                    resolved.identity.resource_id
                ),
                if matches!(attempt, ReaderAttempt::Refused) {
                    status(403)
                } else {
                    ok(identity)
                },
            );
            match attempt {
                ReaderAttempt::Withdraw(cancel) => read.before_reply = Some(cancel),
                ReaderAttempt::Create(tokens) => source = tokens,
                _ => {}
            }
            steps.push(read);
        }
        if create {
            steps.extend([
                get_env(),
                get_env(),
                on(line("GET", id), status(404)),
                on(line("PUT", id), reply(201, &[], "{}")),
                get_app(),
                get_app(),
                revisions(),
                get_env(),
                get_app(),
            ]);
        } else if resume {
            steps.extend([get_env(), get_env(), get_app()]);
            if eligible {
                steps.extend([get_app(), revisions(), get_env(), get_app()]);
            }
        }
        let fake = serve(listener, steps);
        run(&|bound, requested| {
            assert_eq!(bound, (!scale).then_some(operation));
            assert_eq!(requested, bodies);
            let client = ArmClient::reader_at(
                &base,
                requested.clone(),
                IdentitySource::Platform {
                    endpoint: format!("{base}/msi/token"),
                    header: "hdr-secret".into(),
                },
                None,
                (!scale).then(|| source.clone()),
                true,
            )?;
            let client = if scale {
                client
            } else {
                client.with_bound_creates(operation)?
            };
            Ok(Box::new(client))
        });
        let seen = fake.finish();
        let mut puts = seen
            .iter()
            .filter(|request| request.line == line("PUT", id));
        let sent = puts
            .next()
            .map(|request| serde_json::from_slice(&request.body).unwrap());
        assert_eq!(sent.is_some(), create);
        assert!(puts.next().is_none());
        sent
    }

    #[test]
    fn reader_dispatch_requires_the_management_subject_that_verified_the_mapping() {
        let id = bound_app();
        for (object, directory, allowed) in [
            (ACTUATOR, DIRECTORY, true),
            (MI_PRINCIPAL, DIRECTORY, false),
            (ACTUATOR, MI_PRINCIPAL, false),
        ] {
            let (listener, base) = bind();
            let mut steps = vec![
                jwt_token(),
                on(mi_line(), ok(mi_found())),
                jwt_with(
                    json!({"oid": object, "tid": directory.to_ascii_uppercase(), "appid": PRINCIPAL, "iat": 123}),
                ),
            ];
            if allowed {
                steps.push(on(line("PUT", &id), reply(201, &[], "{}")));
            }
            let fake = serve(listener, steps);
            let arm = reader_adapter(&base, &id, Some(READER_TOKEN));
            let subject = arm.associated(&mi(), &reader_body()).unwrap();
            // A fresh adapter exercises the token-refresh path without sleeping.
            let next = reader_adapter(&base, &id, Some(READER_TOKEN));
            let result = next.create(
                &call(&id, reader_create()),
                b"{}".to_vec(),
                Some(&subject),
                &|| Ok(()),
            );
            if allowed {
                assert!(result.is_ok());
            } else {
                assert_eq!(result, Err(refused(ASSOCIATION_UNPROVEN)));
            }
            fake.finish();
        }
    }

    #[test]
    fn a_reader_create_rechecks_pin_permission_after_token_refresh() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let (listener, base) = bind();
        let id = bound_app();
        let valid = Arc::new(AtomicBool::new(true));
        let expire = valid.clone();
        let mut refresh = token();
        refresh.before_reply = Some(Box::new(move || expire.store(false, Ordering::SeqCst)));
        let fake = serve(listener, vec![refresh]);
        let arm = reader_adapter(&base, &id, Some(READER_TOKEN));
        arm.stage_reader_secrets(&id, "t-1", "reader-token", &reader_files(), &mi(), &|| {
            Ok(None)
        })
        .unwrap();
        let result = arm.begin_checked(&call(&id, reader_create()), &|| {
            valid.load(Ordering::SeqCst).then_some(()).ok_or_else(|| {
                ArmError::ReaderCheck(crate::server::tenant_provisioning::aca::evidence::unproven())
            })
        });
        assert_eq!(
            result,
            Err(ArmError::ReaderCheck(
                crate::server::tenant_provisioning::aca::evidence::unproven()
            ))
        );
        assert_eq!(fake.finish().len(), 1);
    }

    /// The reader secret source: a bound create of a reader body sends the
    /// staged, digest-checked projections and the tenant's reader token as
    /// exactly its `configuration.secrets`, once; restaging replaces them.
    /// The legacy token-only layout does not need a workload identity GET.
    #[test]
    fn a_bound_reader_create_sends_exactly_its_staged_secrets() {
        let (listener, base) = bind();
        let id = bound_app();
        let fake = serve(
            listener,
            vec![
                token(),
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ),
            ],
        );
        let arm = reader_adapter(&base, &id, Some(READER_TOKEN));
        let files = reader_files();
        arm.stage_reader_secrets(&id, "t-1", "reader-token", &files, &mi(), &|| Ok(None))
            .unwrap();
        // Restaging replaces the one entry.
        arm.stage_reader_secrets(&id, "t-1", "reader-token", &files, &mi(), &|| Ok(None))
            .unwrap();
        assert_eq!(arm.staged.lock().unwrap().len(), 1);
        let mut foreign = call(&id, reader_create());
        foreign.owner = "vlite-tenant:other".into();
        assert_eq!(
            arm.admit(&foreign).err(),
            Some(refused("reader_secret_source_unproven"))
        );
        arm.begin(&call(&id, reader_create())).unwrap();
        let seen = fake.finish();
        assert_eq!(seen.len(), 2);
        let sent: Value = serde_json::from_slice(&seen[1].body).unwrap();
        let mut expected: Value =
            serde_json::from_slice(&tagged(&reader_body(), OWNER).unwrap()).unwrap();
        let mut secrets: Vec<Value> = files
            .iter()
            .map(|f| json!({"name": f.name, "value": String::from_utf8(f.bytes.clone()).unwrap()}))
            .collect();
        secrets.push(json!({"name": "reader-token", "value": READER_TOKEN}));
        expected["properties"]["configuration"]["secrets"] = json!(secrets);
        assert_eq!(sent, expected);
    }

    /// An unproven encrypted reader must not even open the credential source.
    #[test]
    fn encrypted_reader_proves_identity_before_acquiring_credentials() {
        let name = aca::bound_app_name(BOUND_OP, "reader").unwrap();
        let id = app(&name);
        let tenant = "abcdef0123456789abcdef0123456789";
        let key = super::super::reader_inputs::key_reference(BOUND_OP, tenant, &id).unwrap();
        let mut body = reader_body();
        let template = &mut body["properties"]["template"];
        (
            template["volumes"],
            template["containers"][0]["volumeMounts"],
        ) = aca::reader_token_layout(3);
        let mut env: Vec<_> = aca::READER_PROJECTION_ENV
            .into_iter()
            .zip(["contoso", name.as_str(), "reader", "3"])
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        env.push(json!({"name":"VLITE_ENCRYPTION_KEY_HEX", "secretRef": key}));
        template["containers"][0]["env"] = json!(env);
        let files = reader_files();
        let mut cases: Vec<(&'static str, Vec<Step>)> = unassociated()
            .into_iter()
            .map(|(why, read)| (why, vec![jwt_token(), read]))
            .collect();
        cases.extend([
            ("opaque token", vec![token()]),
            (
                "token without tenant",
                vec![jwt_with(json!({"oid": ACTUATOR, "appid": PRINCIPAL}))],
            ),
            (
                "token with a malformed tenant",
                vec![jwt_with(
                    json!({"oid": ACTUATOR, "appid": PRINCIPAL, "tid": "contoso"}),
                )],
            ),
            (
                "token without object",
                vec![jwt_with(json!({"appid": PRINCIPAL, "tid": DIRECTORY}))],
            ),
            (
                "ambiguous directory",
                vec![jwt_with(
                    json!({"oid":ACTUATOR, "tid": DIRECTORY, "TID":"other"}),
                )],
            ),
        ]);
        for (why, steps) in cases {
            let (listener, base) = bind();
            let fake = serve(listener, steps);
            let mut arm = adapter(&base, vec![(id.clone(), body.clone())], None)
                .with_bound_creates(BOUND_OP)
                .unwrap();
            arm.reader_tokens = Some(Arc::new(|_| panic!("opened reader credentials")));
            let error = arm
                .stage_reader_secrets(&id, tenant, "backend-token-g3", &files, &mi(), &|| Ok(None))
                .unwrap_err();
            assert_eq!(error.code, "identity_association_unproven", "{why}");
            assert!(arm.staged.lock().unwrap().is_empty());
            assert!(!format!("{error:?}").contains("eyJ"), "{why}");
            let seen = fake.finish();
            assert!(
                seen.iter().all(|request| !request.line.starts_with("PUT")),
                "{why}"
            );
        }
    }

    /// Nothing is staged or sent, and no value is repeated, unless every
    /// condition holds: a token source, a bound mapped reader app, a token
    /// reference that is an env secret (not a projection), exactly the
    /// declared names once each, and UTF-8 bytes matching each digest. An
    /// unstaged reader create refuses before any request; an update stays
    /// unfenced. A custody refusal passes through unchanged.
    #[test]
    fn reader_secret_staging_refuses_anything_but_the_declared_checked_set() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = bound_app();
        let files = reader_files();
        let source = || reader_source_refused();
        type Case = (
            ArmClient,
            String,
            &'static str,
            Vec<super::super::reader_inputs::SecretFile>,
        );
        let changed = |change: fn(&mut Vec<super::super::reader_inputs::SecretFile>)| {
            let mut files = reader_files();
            change(&mut files);
            files
        };
        let unbound = {
            let mut arm = adapter(&base, vec![(id.clone(), reader_body())], None);
            arm.reader_tokens = reader_adapter(&base, &id, Some(READER_TOKEN))
                .reader_tokens
                .take();
            arm
        };
        let writer = {
            let mut arm = adapter(&base, mapped(&id), None);
            arm.reader_tokens = reader_adapter(&base, &id, Some(READER_TOKEN))
                .reader_tokens
                .take();
            arm.with_bound_creates(BOUND_OP).unwrap()
        };
        let other = app(&aca::bound_app_name(BOUND_OP, "reader-1").unwrap());
        let cases: Vec<Case> = vec![
            (
                reader_adapter(&base, &id, None),
                id.clone(),
                "reader-token",
                files.clone(),
            ),
            (unbound, id.clone(), "reader-token", files.clone()),
            (writer, id.clone(), "reader-token", files.clone()),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                other,
                "reader-token",
                files.clone(),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "verify-g3",
                files.clone(),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "other-token",
                files.clone(),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| f[0].bytes.push(b' ')),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| {
                    f.pop();
                }),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| {
                    let first = f[0].clone();
                    f.push(first);
                }),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| {
                    let mut extra = f[0].clone();
                    extra.name = "extra-g3".into();
                    f.push(extra);
                }),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| {
                    f[1].bytes = vec![0xff, 0xfe];
                    f[1].sha256 = super::super::sha256_hex(&f[1].bytes);
                }),
            ),
            (
                reader_adapter(&base, &id, Some(READER_TOKEN)),
                id.clone(),
                "reader-token",
                changed(|f| f[2].name = "control-target-g4".into()),
            ),
        ];
        for (at, (arm, app_id, token_ref, files)) in cases.into_iter().enumerate() {
            let error = arm
                .stage_reader_secrets(&app_id, "t-1", token_ref, &files, &mi(), &|| Ok(None))
                .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (source().status, source().code),
                "case {at}"
            );
            assert!(!format!("{error:?}").contains("file"), "case {at}");
            assert!(arm.staged.lock().unwrap().is_empty(), "case {at}");
            if app_id == id && arm.body(&id) == Some(&reader_body()) {
                assert_eq!(
                    arm.begin(&call(&id, reader_create())).unwrap_err(),
                    refused(if arm.bound.is_some() {
                        "reader_secret_source_unproven"
                    } else {
                        "create_primitive_unproven"
                    }),
                    "case {at}"
                );
            }
        }
        // A custody refusal is the source's own, with nothing staged.
        let mut arm = adapter(&base, vec![(id.clone(), reader_body())], None);
        arm.reader_tokens = Some(Arc::new(|_| {
            Err(super::super::conflict("reader_token_custody_unproven", "x"))
        }));
        let arm = arm.with_bound_creates(BOUND_OP).unwrap();
        assert_eq!(
            arm.stage_reader_secrets(&id, "t-1", "reader-token", &files, &mi(), &|| Ok(None))
                .unwrap_err()
                .code,
            "reader_token_custody_unproven"
        );
        assert!(arm.staged.lock().unwrap().is_empty());
        // ITEM-010: the identity staged with the secrets must be well formed
        // and exactly the one the body declares, alone; else nothing is
        // staged and no reader credential is acquired.
        let unacquired: ReaderTokens = Arc::new(|_| -> Result<ReaderCredentials, ApiError> {
            panic!("no reader credential is acquired")
        });
        let identity = |edit: fn(&mut super::super::reader_inputs::Identity)| {
            let mut identity = mi();
            edit(&mut identity);
            identity
        };
        let body = |edit: fn(&mut Value)| {
            let mut body = reader_body();
            edit(&mut body);
            body
        };
        let identity_cases = vec![
            (
                reader_body(),
                identity(|i| i.client_id.make_ascii_uppercase()),
            ),
            (reader_body(), identity(|i| i.client_id = "client".into())),
            (reader_body(), identity(|i| i.resource_id = bound_app())),
            (
                reader_body(),
                identity(|i| i.resource_id = i.resource_id.replace("mi-1", "mi-2")),
            ),
            (
                body(|b| {
                    b["identity"]["userAssignedIdentities"][MI_ID.replace("mi-1", "mi-2")] =
                        json!({})
                }),
                mi(),
            ),
            (
                body(|b| b["identity"]["type"] = json!("SystemAssigned, UserAssigned")),
                mi(),
            ),
            (body(|b| b["Identity"] = json!({})), mi()),
            (
                body(|b| b["identity"]["Type"] = json!("SystemAssigned")),
                mi(),
            ),
            (
                body(|b| {
                    b["identity"]["userAssignedIdentities"][MI_ID] =
                        json!({"principalId": ACTUATOR})
                }),
                mi(),
            ),
            (
                body(|b| {
                    b.as_object_mut().unwrap().remove("identity");
                }),
                mi(),
            ),
        ];
        for (at, (body, identity)) in identity_cases.into_iter().enumerate() {
            let mut arm = adapter(&base, vec![(id.clone(), body)], None);
            arm.reader_tokens = Some(unacquired.clone());
            let arm = arm.with_bound_creates(BOUND_OP).unwrap();
            assert_eq!(
                arm.stage_reader_secrets(&id, "t-1", "reader-token", &files, &identity, &|| Ok(
                    None
                ))
                .unwrap_err()
                .code,
                "reader_secret_source_unproven",
                "identity case {at}"
            );
            assert!(arm.staged.lock().unwrap().is_empty(), "identity case {at}");
        }
        // Staged, an update is still unfenced.
        let arm = reader_adapter(&base, &id, Some(READER_TOKEN));
        arm.stage_reader_secrets(&id, "t-1", "reader-token", &files, &mi(), &|| Ok(None))
            .unwrap();
        let update = Verb::Update {
            config_digest: digest::config_digest(&reader_body()),
        };
        assert_eq!(
            arm.begin(&call(&id, update)),
            Err(refused("update_fence_unproven"))
        );
        // A failed restage, even through a differently cased ARM ID, must
        // not leave the last valid generation available to a later create.
        assert!(arm.admit(&call(&id, reader_create())).is_ok());
        assert!(
            arm.stage_reader_secrets(
                &id.to_ascii_uppercase(),
                "t-1",
                "reader-token",
                &files[1..],
                &mi(),
                &|| Ok(None)
            )
            .is_err()
        );
        assert_eq!(
            arm.begin(&call(&id, reader_create())),
            Err(refused("reader_secret_source_unproven"))
        );
        assert!(fake.finish().is_empty());
    }

    /// The production reader-source adapter still refuses a body declaring
    /// a Secret volume other than exactly the reader layout, and a body
    /// already stating secrets is never merged.
    #[test]
    fn the_reader_source_adapter_refuses_other_secret_volumes_and_stated_secrets() {
        let id = app("app-1");
        let tokens: ReaderTokens = Arc::new(|_| Err(super::super::conflict("unused", "x")));
        let mut other = reader_body();
        other["properties"]["template"]["volumes"][0]["storageType"] = json!("secret");
        let error = ArmClient::with_reader_source(
            BTreeMap::from([(id.clone(), other)]),
            IdentitySource::Imds,
            None,
            tokens.clone(),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "reader_secret_source_unproven");
        ArmClient::with_reader_source(
            BTreeMap::from([(id, reader_body())]),
            IdentitySource::Imds,
            None,
            tokens,
        )
        .unwrap();
        let mut stated = reader_body();
        stated["properties"]["configuration"]["secrets"] = json!([]);
        let body = tagged(&stated, OWNER).unwrap();
        assert_eq!(
            with_secrets(body, &[("a".into(), "b".into())]),
            Err(refused("body_invalid"))
        );
    }

    /// The isolation proof's actuator binds the PUT's token: a token for any
    /// other object ID (a misconfigured client ID) is refused after only the
    /// token request, before anything reaches the group.
    #[test]
    fn a_bound_create_sends_nothing_under_a_token_for_another_actuator() {
        let id = bound_app();
        for (actuator, puts) in [
            ("99999999-0000-0000-0000-000000000000", 1),
            ("99999999-0000-0000-0000-00000000000A", 0),
            ("88888888-0000-0000-0000-000000000000", 0),
        ] {
            let (listener, base) = bind();
            let mut steps = vec![jwt_token()];
            if puts == 1 {
                steps.push(on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ));
            }
            let fake = serve(listener, steps);
            let arm = bound_adapter(&base, &id).with_actuator(actuator);
            let begun = arm.begin(&call(&id, create()));
            let seen = fake.finish();
            assert_eq!(
                seen.iter().filter(|r| r.line.starts_with("PUT ")).count(),
                puts
            );
            if puts == 0 {
                assert_eq!(begun, Err(refused("actuator_identity_mismatch")));
            } else {
                assert!(begun.is_ok());
            }
        }
    }

    /// An RBAC read is one GET of a plain Authorization path; anything else
    /// is refused before a token or request.
    /// The production served observation: one ARM readback of the writer
    /// app, then one `/ready` GET at exactly its internal FQDN; an absent,
    /// unreadable or unqualified app sends no `/ready` GET, and a redirect,
    /// non-200, oversized or non-JSON `/ready` answer refuses.
    #[test]
    fn served_fetch_reads_back_the_app_then_its_own_internal_ready() {
        use super::super::Served;
        let id = app("vlw-abc");
        let fqdn = "vlw-abc.internal.blue-1.westus2.azurecontainerapps.io";
        let readback = json!({
            "id": id,
            "properties": {"configuration": {"ingress": {
                "external": false, "fqdn": fqdn, "allowInsecure": false
            }}}
        });
        let ready = json!({"status": "ready", "mode": "writer", "epoch": 3});
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                token(),
                on(line("GET", &id), ok(readback.clone())),
                on("GET /ready", ok(ready.clone())),
            ],
        );
        let arm = adapter(&base, Vec::new(), None);
        let http = azure::client(true).unwrap();
        let served = Served::fetch(
            &id,
            |id| arm.app_readback(id),
            |url| {
                assert_eq!(url.as_str(), format!("https://{fqdn}/ready"));
                Served::ready_get_with(&http, &Url::parse(&format!("{base}/ready")).unwrap())
            },
        )
        .unwrap();
        assert_eq!(served, Served::for_test(fqdn, 3));
        assert_eq!(fake.finish().len(), 3);

        let no_ready = |url: &Url| -> Result<Value, String> { panic!("unexpected GET {url}") };
        let refusal = |found: Result<Option<Value>, String>| {
            Served::fetch(&id, |_| found, no_ready).unwrap_err().code
        };
        assert_eq!(refusal(Ok(None)), "writer_absent");
        assert_eq!(refusal(Err("http_403".into())), "writer_unobserved");
        let mut external = readback.clone();
        external["properties"]["configuration"]["ingress"]["external"] = json!(true);
        assert_eq!(refusal(Ok(Some(external))), "served_endpoint_unproven");
        assert_eq!(
            arm.app_readback(&format!("{SCOPE}/managedEnvironments/env-1")),
            Err("app_invalid".into())
        );

        let answers = [
            reply(
                302,
                &[("location", "https://elsewhere.example/ready")],
                "{}",
            ),
            reply(503, &[], &ready.to_string()),
            ok(json!({"pad": "x".repeat(70 * 1024)})),
            reply(200, &[], "not json"),
            reply(
                200,
                &[],
                r#"{"status":"starting","status":"ready","mode":"writer","epoch":3}"#,
            ),
        ];
        for answer in answers {
            let (listener, base) = bind();
            let fake = serve(listener, vec![on("GET /ready", answer)]);
            let code = Served::fetch(
                &id,
                |_| Ok(Some(readback.clone())),
                |_| Served::ready_get_with(&http, &Url::parse(&format!("{base}/ready")).unwrap()),
            )
            .unwrap_err()
            .code;
            fake.finish();
            assert_eq!(code, "writer_unready");
        }
        for url in [
            "http://vlw-abc.internal.x.io/ready",
            "https://vlw-abc.internal.x.io/other",
            "https://vlw-abc.internal.x.io/ready?x=1",
        ] {
            assert_eq!(
                Served::ready_get(&Url::parse(url).unwrap()),
                Err("url_invalid".into())
            );
        }
    }

    #[test]
    fn an_authorization_read_gets_only_a_plain_authorization_path() {
        let path = format!(
            "{}/roleAssignments",
            SCOPE.replace("Microsoft.App", "Microsoft.Authorization")
        );
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    format!("GET {path}?api-version=2022-04-01"),
                    ok(json!({"value": []})),
                ),
            ],
        );
        let arm = adapter(&base, Vec::new(), None);
        for bad in [
            "/subscriptions/x/providers/Microsoft.App/containerApps",
            "relative/providers/Microsoft.Authorization/roleAssignments",
            "/subscriptions/x/providers/Microsoft.Authorization/roleAssignments?$filter=x",
            "/subscriptions/x/../providers/Microsoft.Authorization/roleAssignments",
            "/subscriptions/x/providers/Microsoft.Authorization/roleAssignments%2F..",
        ] {
            assert_eq!(
                arm.authorization_read(bad, "2022-04-01"),
                Err("path_invalid".into())
            );
        }
        assert_eq!(
            arm.authorization_read(&path, "2022-04-01&x=1"),
            Err("path_invalid".into())
        );
        let body = arm.authorization_read(&path, "2022-04-01").unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"value": []})
        );
        assert_eq!(fake.finish().len(), 2);
    }

    #[test]
    fn a_bound_create_needs_observation_time_left_after_identity_lookup() {
        let id = bound_app();
        for (now, code) in [
            (DEADLINE, "observation_expired"),
            (START - 1, "clock_unavailable"),
        ] {
            let (listener, base) = bind();
            let mut arm = bound_adapter(&base, &id);
            let clock = TestClock::install(&mut arm, START);
            let fake = serve(listener, vec![clock.during(jwt_token(), now)]);
            let result = arm.begin(&call(&id, create()));
            assert_eq!(fake.finish().len(), 1);
            assert_eq!(result, Err(refused(code)));
        }

        let (listener, base) = bind();
        let mut arm = bound_adapter(&base, &id);
        let clock = TestClock::install(&mut arm, START);
        let fake = serve(
            listener,
            vec![
                clock.during(jwt_token(), DEADLINE - 1),
                clock.during(on(line("PUT", &id), status(202)), DEADLINE),
            ],
        );
        let handle = arm.begin(&call(&id, create())).unwrap();
        assert_eq!(handle, v1(format!("resource:{id}")));
        assert_eq!(arm.poll(&handle), Err(ArmError::Unknown));
        assert_eq!(fake.finish().len(), 2);
    }

    /// The final pre-send check can block (it rereads the writer
    /// authority): one that outlives the observation budget sends nothing.
    #[test]
    fn a_bound_create_needs_observation_time_left_after_its_final_check() {
        let id = bound_app();
        let (listener, base) = bind();
        let mut arm = bound_adapter(&base, &id);
        let clock = TestClock::install(&mut arm, START);
        let fake = serve(listener, vec![clock.during(jwt_token(), DEADLINE - 1)]);
        let checks = std::cell::Cell::new(0);
        let result = arm.begin_checked(&call(&id, create()), &|| {
            checks.set(checks.get() + 1);
            if checks.get() == 2 {
                clock.set(DEADLINE);
            }
            Ok(())
        });
        assert_eq!(checks.get(), 2);
        assert_eq!(result, Err(refused("observation_expired")));
        assert_eq!(fake.finish().len(), 1);
    }

    /// Whatever the reply, nothing is retried: a dropped connection, a 5xx,
    /// an uncoded 4xx or a monitor off the base leaves a readback handle
    /// (outcome unknown); only a coded ARM rejection is refused.
    #[test]
    fn a_bound_create_never_retries_and_keeps_unknown_outcomes_pollable() {
        let id = bound_app();
        let resource = v1(format!("resource:{id}"));
        let cases: Vec<(Step, Result<String, ArmError>)> = vec![
            (dropped(line("PUT", &id)), Ok(resource.clone())),
            (on(line("PUT", &id), status(500)), Ok(resource.clone())),
            (on(line("PUT", &id), status(409)), Ok(resource.clone())),
            (
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[("azure-asyncoperation", "https://elsewhere.example/op")],
                        "{}",
                    ),
                ),
                Ok(resource.clone()),
            ),
            (on(line("PUT", &id), status(200)), Ok(resource.clone())),
            (
                on(
                    line("PUT", &id),
                    arm_error(409, "ContainerAppOperationInProgress"),
                ),
                Err(refused("ContainerAppOperationInProgress")),
            ),
            (
                on(line("PUT", &id), arm_error(403, "AuthorizationFailed")),
                Err(refused("AuthorizationFailed")),
            ),
        ];
        for (step, expected) in cases {
            let (listener, base) = bind();
            let fake = serve(listener, vec![jwt_token(), step]);
            let arm = bound_adapter(&base, &id);
            assert_eq!(arm.begin(&call(&id, create())), expected);
            assert_eq!(fake.finish().len(), 2);
        }
        // No token: nothing was sent.
        let (listener, base) = bind();
        let fake = serve(listener, vec![on(TOKEN, status(500))]);
        let arm = bound_adapter(&base, &id);
        assert_eq!(
            arm.begin(&call(&id, create())),
            Err(refused("token_unavailable"))
        );
        assert_eq!(fake.finish().len(), 1);
        // A stopped clock refuses before any token.
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let mut arm = bound_adapter(&base, &id);
        *TestClock::install(&mut arm, START).sample.lock().unwrap() = None;
        assert_eq!(
            arm.begin(&call(&id, create())),
            Err(refused("clock_unavailable"))
        );
        assert!(fake.finish().is_empty());
    }

    /// The PUT is an upsert, so our tag proves nothing on its own: a bound
    /// app reads as ours only when ARM records our own principal as its
    /// creator. Anything else stays unknown (never adopted, never settled).
    #[test]
    fn a_bound_app_reads_as_ours_only_with_our_creator_provenance() {
        let id = bound_app();
        let listing = || {
            let name = id.rsplit('/').next().unwrap();
            on(
                line("GET", &format!("{id}/revisions")),
                page(vec![entry(&format!("{name}--r1"), true, 1, IMAGE)], None),
            )
        };
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, Some(OWNER), PRINCIPAL)),
                ),
                listing(),
            ],
        );
        let observed = bound_adapter(&base, &id).read(&id).unwrap().unwrap();
        assert_eq!(observed.owner.as_deref(), Some(OWNER));
        assert_eq!(
            observed.config_digest,
            digest::config_digest(&desired(IMAGE))
        );
        fake.finish();
        let uppercase = bound_found(&id, Some(OWNER), &PRINCIPAL.to_ascii_uppercase());
        let mut managed = bound_found(&id, Some(OWNER), PRINCIPAL);
        managed["systemData"]["createdByType"] = json!("ManagedIdentity");
        // The token's oid is never the recorded creator (live probe).
        let object_id = bound_found(&id, Some(OWNER), "99999999-0000-0000-0000-000000000000");
        let mut missing = bound_found(&id, Some(OWNER), PRINCIPAL);
        missing.as_object_mut().unwrap().remove("systemData");
        let mut user = bound_found(&id, Some(OWNER), PRINCIPAL);
        user["systemData"]["createdByType"] = json!("User");
        let foreign = bound_found(&id, Some(OWNER), "someone@example.com");
        for (found, expected) in [
            (uppercase, true),
            (managed, false),
            (object_id, false),
            (missing, false),
            (user, false),
            (foreign, false),
        ] {
            let (listener, base) = bind();
            let mut script = vec![jwt_token(), on(line("GET", &id), ok(found))];
            if expected {
                script.push(listing());
            }
            let fake = serve(listener, script);
            let read = bound_adapter(&base, &id).read(&id);
            assert_eq!(read.is_ok(), expected, "{read:?}");
            fake.finish();
        }
        // A token that names no principal proves no provenance.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, Some(OWNER), PRINCIPAL)),
                ),
            ],
        );
        assert_eq!(bound_adapter(&base, &id).read(&id), Err(ArmError::Unknown));
        fake.finish();
        // An untagged app there is someone else's: reported, for the
        // driver's never-adopt pre-read, without provenance.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, None, "someone@example.com")),
                ),
                listing(),
            ],
        );
        let observed = bound_adapter(&base, &id).read(&id).unwrap().unwrap();
        assert_eq!(observed.owner, None);
        fake.finish();
        // An unbound adapter reads as before, with no provenance check.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, Some(OWNER), "someone@example.com")),
                ),
                listing(),
            ],
        );
        let observed = adapter(&base, mapped(&id), None)
            .read(&id)
            .unwrap()
            .unwrap();
        assert_eq!(observed.owner.as_deref(), Some(OWNER));
        fake.finish();
    }

    /// The bound create is not a create-only or ownership fence (review of
    /// a1b505bf), which is why production binds one only inside a proven
    /// RBAC isolation boundary, where no supported competitor can write: a
    /// competing
    /// creator that lands after the pre-read is overwritten by our single
    /// PUT and only detected afterwards (its provenance stays foreign), and
    /// a late dispatch of an earlier attempt by our own identity reads as
    /// ours, since provenance names the identity, not the dispatch.
    #[test]
    fn a_competing_creator_or_late_dispatch_is_not_fenced_by_a_bound_create() {
        let id = bound_app();
        let competitor = "someone@example.com";
        // The pre-read saw nothing; a competitor then created the app. Our
        // PUT is still dispatched (ARM upserts), so nothing prevented it.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("PUT", &id),
                    reply(
                        200,
                        &[],
                        &bound_found(&id, Some(OWNER), competitor).to_string(),
                    ),
                ),
            ],
        );
        let arm = bound_adapter(&base, &id);
        assert_eq!(
            arm.begin(&call(&id, create())),
            Ok(v1(format!("resource:{id}")))
        );
        assert!(fake.finish()[1].line.starts_with("PUT "));
        // Afterwards it is detected, not adopted: the readback is unknown.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, Some(OWNER), competitor)),
                ),
            ],
        );
        assert_eq!(bound_adapter(&base, &id).read(&id), Err(ArmError::Unknown));
        fake.finish();
        // A late PUT of an earlier attempt by the same identity is
        // indistinguishable from this attempt's create.
        let (listener, base) = bind();
        let name = id.rsplit('/').next().unwrap().to_owned();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(
                    line("GET", &id),
                    ok(bound_found(&id, Some(OWNER), PRINCIPAL)),
                ),
                on(
                    line("GET", &format!("{id}/revisions")),
                    page(vec![entry(&format!("{name}--r1"), true, 1, IMAGE)], None),
                ),
            ],
        );
        assert!(bound_adapter(&base, &id).read(&id).unwrap().is_some());
        fake.finish();
        // So the production adapter, even given the operation ID, refuses
        // every new create before any token or request.
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let build = super::super::worker::production_arm(None, None, None);
        let mut bodies = BTreeMap::new();
        bodies.insert(id.clone(), desired(IMAGE));
        let production = build(Some(BOUND_OP), &bodies).unwrap();
        assert!(!production.dispatches_new_creates());
        assert_eq!(
            production.begin(&call(&id, create())),
            Err(refused("create_primitive_unproven"))
        );
        assert!(fake.finish().is_empty());
        let _ = base;
    }

    /// The offline profile precondition: every owned app is bound.
    #[test]
    fn a_profile_requires_bound_names_for_every_owned_app() {
        let profile = |name: &str| {
            let document = json!({"resources": [
                {"id": format!("{SCOPE}/managedEnvironments/env-1"), "ownership": "verified",
                    "body": {"location": "westus2"}},
                {"id": app(name), "ownership": "owned", "body": desired(IMAGE)}
            ]});
            aca::Profile::parse(document.to_string().as_bytes()).unwrap()
        };
        let bound = aca::bound_app_name(BOUND_OP, "writer").unwrap();
        assert!(profile(&bound).require_bound_creates(BOUND_OP).is_ok());
        let error = profile("app-1")
            .require_bound_creates(BOUND_OP)
            .unwrap_err();
        assert_eq!(error.code, "create_name_unbound");
        let other = "fedcba9876543210fedcba9876543210";
        assert_eq!(
            profile(&bound)
                .require_bound_creates(other)
                .unwrap_err()
                .code,
            "create_name_unbound"
        );
    }

    // ------------------------------------------------ writer key delivery

    const ACTUATOR: &str = "99999999-0000-0000-0000-000000000000";
    const SEED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    use reqwest::Method;

    /// The retained writer launch: one container reading `seed-key`.
    fn key_body() -> Value {
        let mut body = desired(IMAGE);
        body["properties"]["template"]["containers"][0]["env"] =
            json!([{"name": "VLITE_SEED_KEY", "secretRef": "seed-key"}]);
        body
    }

    fn key_adapter(base: &str, id: &str) -> ArmClient {
        adapter(base, vec![(id.to_owned(), key_body())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator(ACTUATOR)
    }

    /// A request as `delivery::deliver` builds it, at the public ARM URL.
    fn key_request(method: Method, id: &str, body: Option<&Value>) -> reqwest::blocking::Request {
        use super::super::seed::custody::delivery::{API_VERSION as V, BASE};
        let url = Url::parse(&format!("{BASE}{id}?api-version={V}")).unwrap();
        let mut request = reqwest::blocking::Request::new(method, url);
        if let Some(body) = body {
            *request.body_mut() = Some(serde_json::to_vec(body).unwrap().into());
        }
        request
    }

    /// The one value-bearing body: the tagged launch plus one secret.
    fn key_put(secrets: Value) -> Value {
        let mut body: Value = serde_json::from_slice(&tagged(&key_body(), OWNER).unwrap()).unwrap();
        body["properties"]["configuration"]["secrets"] = secrets;
        body
    }

    fn sent(
        delivery: &KeyDelivery<'_>,
        request: reqwest::blocking::Request,
    ) -> Result<(u16, Vec<u8>), String> {
        use super::super::seed::custody::delivery::Transport;
        let confirm: Option<&dyn Fn() -> Result<(), ApiError>> =
            if delivery.successor.is_some() && request.method() == Method::PUT {
                Some(&|| Ok(()))
            } else {
                None
            };
        delivery
            .send(request, confirm)
            .map(|reply| (reply.status, reply.bytes))
            .map_err(|error| error.code.to_string())
    }

    /// Key delivery needs both the bound create contract and the proven
    /// actuator; without either, nothing is built or sent.
    #[test]
    fn key_delivery_needs_a_bound_adapter_with_a_proven_actuator() {
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = bound_app();
        let unbound = adapter(&base, vec![(id.clone(), key_body())], None);
        let bound = adapter(&base, vec![(id.clone(), key_body())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap();
        for arm in [unbound.with_actuator(ACTUATOR), bound] {
            assert_eq!(
                arm.key_delivery(OWNER).err().unwrap().code,
                "create_primitive_unproven"
            );
        }
        assert!(fake.finish().is_empty());
    }

    #[test]
    fn key_delivery_reads_storage_only_as_an_authenticated_environment_child() {
        use super::super::seed::custody::delivery::Transport;
        let (listener, base) = bind();
        let env = format!("{SCOPE}/managedEnvironments/env-1");
        let storage = format!("{env}/storages/share-1");
        let child = json!({"id":storage, "name":"share-1"});
        let fake = serve(
            listener,
            vec![token(), on(line("GET", &storage), ok(child.clone()))],
        );
        let id = bound_app();
        let arm = key_adapter(&base, &id);
        let transport = arm.key_delivery(OWNER).unwrap();
        for invalid in [&id, &env, &format!("{storage}/listSecrets")] {
            assert!(transport.storage(invalid).is_err());
        }
        assert_eq!(transport.storage(&storage), Ok(Some(child)));
        let seen = fake.finish();
        assert_eq!(seen[1].header("authorization"), Some("Bearer arm-token"));
        assert!(seen[1].body.is_empty());
    }

    /// Only the public URL of the one mapped, operation-bound writer, by one
    /// GET or PUT, is served; anything else refuses before any request.
    #[test]
    fn key_delivery_serves_only_the_bound_writer_url() {
        use super::super::seed::custody::delivery::BASE;
        let (listener, base) = bind();
        let fake = serve(listener, vec![]);
        let id = bound_app();
        let foreign =
            app(&aca::bound_app_name("fedcba9876543210fedcba9876543210", "writer").unwrap());
        let arm = adapter(
            &base,
            vec![
                (id.clone(), key_body()),
                (foreign.clone(), key_body()),
                (app("app-1"), key_body()),
            ],
            None,
        )
        .with_bound_creates(BOUND_OP)
        .unwrap()
        .with_actuator(ACTUATOR);
        let delivery = arm.key_delivery(OWNER).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &foreign, None)),
            Err("create_name_unbound".into())
        );
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &app("app-1"), None)),
            Err("create_name_unbound".into())
        );
        let unmapped = app(&aca::bound_app_name(BOUND_OP, "reader-1").unwrap());
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &unmapped, None)),
            Err("writer_key_delivery_refused".into())
        );
        for url in [
            format!("{base}{id}?api-version={API_VERSION}"),
            format!("{BASE}{id}?api-version=2024-03-01"),
            format!("{BASE}{id}?api-version={API_VERSION}&x=1"),
            format!("{BASE}{id}/listSecrets?api-version={API_VERSION}"),
            format!("{BASE}{id}"),
        ] {
            let request = reqwest::blocking::Request::new(Method::GET, Url::parse(&url).unwrap());
            let code = sent(&delivery, request).unwrap_err();
            assert!(
                ["writer_key_delivery_refused", "create_name_unbound"].contains(&code.as_str()),
                "{url}: {code}"
            );
        }
        for method in [Method::POST, Method::DELETE, Method::PATCH] {
            assert_eq!(
                sent(&delivery, key_request(method, &id, None)),
                Err("writer_key_delivery_refused".into())
            );
        }
        // A PUT before the writer reads absent sends nothing, not even a token.
        assert_eq!(
            sent(
                &delivery,
                key_request(
                    Method::PUT,
                    &id,
                    Some(&key_put(json!([{"name": "seed-key", "value": SEED}])))
                )
            ),
            Err("writer_key_delivery_refused".into())
        );
        assert!(fake.finish().is_empty());
    }

    /// A GET reads absent as 404, an app ARM records as created by our
    /// identity as 200, and anything else (a foreign creator, an error) as
    /// unknown, never as present-and-ours.
    #[test]
    fn key_delivery_reads_a_foreign_creator_as_unknown() {
        let id = bound_app();
        for (answer, expected) in [
            (status(404), Ok(404)),
            (ok(bound_found(&id, Some(OWNER), PRINCIPAL)), Ok(200)),
            (
                ok(bound_found(&id, Some(OWNER), "someone-else")),
                Err("writer_key_delivery_unconfirmed".to_owned()),
            ),
            (
                status(403),
                Err("writer_key_delivery_unconfirmed".to_owned()),
            ),
        ] {
            let (listener, base) = bind();
            let fake = serve(listener, vec![jwt_token(), on(line("GET", &id), answer)]);
            let arm = key_adapter(&base, &id);
            let delivery = arm.key_delivery(OWNER).unwrap();
            let got =
                sent(&delivery, key_request(Method::GET, &id, None)).map(|(status, _)| status);
            assert_eq!(got, expected);
            fake.finish();
        }
    }

    /// After an absent read, a body other than the tagged launch with one
    /// referenced 64-hex secret is refused with no PUT; the exact body is
    /// sent once with the actuator's token, and never again.
    #[test]
    fn key_delivery_sends_one_exact_put_after_an_absent_read() {
        let id = bound_app();
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(line("GET", &id), status(404)),
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ),
            ],
        );
        let arm = key_adapter(&base, &id);
        let delivery = arm.key_delivery(OWNER).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &id, None))
                .unwrap()
                .0,
            404
        );
        let good = key_put(json!([{"name": "seed-key", "value": SEED}]));
        let mut retagged = good.clone();
        retagged["tags"]["vlite-tenant"] = json!("vlite-tenant:other");
        let mut imaged = good.clone();
        imaged["properties"]["template"]["containers"][0]["image"] =
            json!("example.azurecr.io/other:2");
        let mut extra = good.clone();
        extra["properties"]["configuration"]["ingress"] = json!({"external": true});
        for bad in [
            key_put(json!([])),
            key_put(json!([{"name": "seed-key", "value": SEED}, {"name": "x", "value": SEED}])),
            key_put(json!([{"name": "seed-key", "value": SEED.to_ascii_uppercase()}])),
            key_put(json!([{"name": "seed-key", "value": &SEED[1..]}])),
            key_put(json!([{"name": "other", "value": SEED}])),
            key_put(json!([{"name": "seed-key", "value": SEED, "keyVaultUrl": "https://x"}])),
            retagged,
            imaged,
            extra,
        ] {
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&bad))),
                Err("writer_key_delivery_refused".into()),
                "{bad}"
            );
        }
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good)))
                .unwrap()
                .0,
            201
        );
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            Err("writer_key_delivery_refused".into())
        );
        let seen = fake.finish();
        let put = &seen[2];
        assert!(
            put.header("authorization")
                .unwrap()
                .starts_with("Bearer eyJ")
        );
        assert_eq!(serde_json::from_slice::<Value>(&put.body).unwrap(), good);
    }

    /// Candidate C: the retained writer launch with the exact generated
    /// seed installer of `BOUND_OP`, and its key secret's name.
    fn installer_body() -> (Value, String) {
        let reference = aca::seed_key_reference(BOUND_OP).unwrap();
        let key = reference.split_once('@').unwrap().0.to_owned();
        let mut body = desired(IMAGE);
        let template = &mut body["properties"]["template"];
        let main = &mut template["containers"][0];
        main["resources"] = json!({"cpu": 0.5, "memory": "1Gi"});
        main["env"] = json!([{"name": "VLITE_ENCRYPTION_KEY_HEX", "secretRef": key}]);
        main["volumeMounts"] = json!([
            {"volumeName": "data", "mountPath": "/data"},
            aca::seed_token_mount(), aca::seed_runtime_mount()
        ]);
        template["volumes"] = json!([
            {"name": "data", "storageType": "AzureFile", "storageName": "tenant-data"},
            aca::seed_install_volume(BOUND_OP).unwrap(),
            aca::seed_token_volume(BOUND_OP).unwrap(), aca::seed_runtime_volume(BOUND_OP)
        ]);
        template["initContainers"] =
            json!([aca::seed_install_init(BOUND_OP, &template["containers"][0]).unwrap()]);
        body["identity"] = declared();
        assert_eq!(
            aca::seed_install_operation(&body).as_deref(),
            Some(BOUND_OP)
        );
        (body, key)
    }

    /// The installer adapter's associate step, as `delivery::deliver`
    /// asks it, for the writer `id`'s public URL.
    fn associate(
        delivery: &KeyDelivery<'_>,
        id: &str,
        identity: &super::super::reader_inputs::Identity,
    ) -> Result<(), String> {
        use super::super::seed::custody::delivery::Transport;
        delivery
            .associate(key_request(Method::GET, id, None).url(), identity)
            .map_err(|error| error.code.to_string())
    }

    /// An installer profile's one create carries exactly the bound key
    /// first, the bound bundle second and its writer's distinct inert
    /// startup token third, then exactly the bound configuration files.
    /// ITEM-010: only after one pinned read proved its declared identity.
    #[test]
    fn key_delivery_of_an_installer_sends_exactly_the_key_and_its_bundle() {
        let id = bound_app();
        let (body, key) = installer_body();
        let bundle = aca::seed_bundle_name(BOUND_OP).unwrap();
        let token = aca::seed_token_name(BOUND_OP).unwrap();
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(line("GET", &id), status(404)),
                on(mi_line(), ok(mi_found())),
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ),
            ],
        );
        let arm = adapter(&base, vec![(id.clone(), body.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator(ACTUATOR);
        let delivery = arm.key_delivery(OWNER).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &id, None))
                .unwrap()
                .0,
            404
        );
        associate(&delivery, &id, &mi()).unwrap();
        let put = |mut secrets: Value| {
            let mut sent: Value = serde_json::from_slice(&tagged(&body, OWNER).unwrap()).unwrap();
            secrets.as_array_mut().unwrap().extend(
                super::super::seed::custody::runtime::layout(BOUND_OP)
                    .map(|(_, name)| json!({"name":name,"value":"{\"field\":1}"})),
            );
            sent["properties"]["configuration"]["secrets"] = secrets;
            sent
        };
        let k = json!({"name": key, "value": SEED});
        let b = json!({"name": bundle, "value": "{\"schema\":\"x\"}"});
        let t = json!({"name": token, "value": "f".repeat(64)});
        let large = "x".repeat(super::super::seed::install::MAX_BUNDLE + 1);
        for bad in [
            put(json!([k])),
            put(json!([k, b])),
            put(json!([b, k, t])),
            put(json!([k, t, b])),
            put(json!([k, b, t, {"name": "x", "value": SEED}])),
            put(json!([k, {"name": bundle, "value": ""}, t])),
            put(json!([k, {"name": bundle, "value": large}, t])),
            put(json!([k, {"name": "b0000000000000000-g1", "value": "x"}, t])),
            put(json!([k, {"name": bundle, "value": "x", "keyVaultUrl": "https://x"}, t])),
            put(json!([{"name": bundle, "value": SEED}, b, t])),
            // The token: missing, reusing the key, not 64 lowercase hex,
            // misnamed, the reader's name, or with any other member.
            put(json!([k, b, {"name": token, "value": SEED}])),
            put(json!([k, b, {"name": token, "value": "F".repeat(64)}])),
            put(json!([k, b, {"name": token, "value": "f".repeat(63)}])),
            put(json!([k, b, {"name": token, "value": "{\"schema\":\"x\"}"}])),
            put(json!([k, b, {"name": "t0000000000000000-g1", "value": "f".repeat(64)}])),
            put(json!([k, b, {"name": "backend-token-g1", "value": "f".repeat(64)}])),
            put(
                json!([k, b, {"name": token, "value": "f".repeat(64), "keyVaultUrl": "https://x"}]),
            ),
        ] {
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&bad))),
                Err("writer_key_delivery_refused".into())
            );
        }
        // Only the exact generated init container is sent: a changed,
        // foreign, extra, missing or respelled one is refused at ARM.
        let init = |edit: &dyn Fn(&mut Value)| {
            let mut sent = put(json!([k, b, t]));
            edit(&mut sent["properties"]["template"]);
            sent
        };
        for bad in [
            init(&|t| t["initContainers"][0]["image"] = json!("busybox")),
            init(&|t| t["initContainers"][0]["args"][1] = json!("seed-writer")),
            init(&|t| t["initContainers"][0]["env"][0]["secretRef"] = json!("other-g1")),
            init(&|t| {
                t["initContainers"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "foreign", "image": "busybox"}))
            }),
            init(&|t| t["initContainers"] = json!([])),
            init(&|t| {
                t.as_object_mut().unwrap().remove("initContainers");
            }),
            init(&|t| {
                let generated = t.as_object_mut().unwrap().remove("initContainers").unwrap();
                t["InitContainers"] = generated;
            }),
            init(&|t| {
                t["initContainers"] = json!([aca::seed_install_init(
                    "fedcba9876543210fedcba9876543210",
                    &t["containers"][0]
                )
                .unwrap()])
            }),
        ] {
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&bad))),
                Err("writer_key_delivery_refused".into())
            );
        }
        let good = put(json!([k, b, t]));
        for (field, invalid) in [
            ("name", json!("wrong-name")),
            ("value", json!("[]")),
            ("value", json!("{\"a\":1,\"a\":2}")),
            ("value", json!("")),
            ("keyVaultUrl", json!("https://example.invalid")),
        ] {
            let mut bad = good.clone();
            bad["properties"]["configuration"]["secrets"][3][field] = invalid;
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&bad))),
                Err("writer_key_delivery_refused".into())
            );
        }
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good)))
                .unwrap()
                .0,
            201
        );
        let seen = fake.finish();
        assert!(seen[2].body.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&seen[3].body).unwrap(),
            good
        );

        // The same secrets for a profile without the installer are refused.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let mut plain = body.clone();
        let template = plain["properties"]["template"].as_object_mut().unwrap();
        template.remove("initContainers");
        template["volumes"].as_array_mut().unwrap().truncate(1);
        template["containers"][0]["volumeMounts"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        let arm = adapter(&base, vec![(id.clone(), plain.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator(ACTUATOR);
        let delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        for secrets in [json!([k, b]), json!([k, b, t]), json!([k, t])] {
            let mut extra: Value = serde_json::from_slice(&tagged(&plain, OWNER).unwrap()).unwrap();
            extra["properties"]["configuration"]["secrets"] = secrets;
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&extra))),
                Err("writer_key_delivery_refused".into())
            );
        }
        fake.finish();
    }

    /// ITEM-010: an installer's one secret-bearing create is sent only after
    /// one pinned read of its declared identity proved exactly that
    /// resource and client ID, a valid principal distinct from the actuator,
    /// in the management token's own valid directory tenant. Anything else
    /// refuses with no PUT, ever, from that adapter; nothing is retried and
    /// no refusal repeats a token or reply. A key-only create is unchanged.
    #[test]
    fn key_delivery_of_an_installer_sends_nothing_unless_its_identity_is_associated() {
        let id = bound_app();
        let (body, key) = installer_body();
        let secrets = json!([
            {"name": key, "value": SEED},
            {"name": aca::seed_bundle_name(BOUND_OP).unwrap(), "value": "{\"schema\":\"x\"}"},
            {"name": aca::seed_token_name(BOUND_OP).unwrap(), "value": "f".repeat(64)},
        ]);
        let mut good: Value = serde_json::from_slice(&tagged(&body, OWNER).unwrap()).unwrap();
        good["properties"]["configuration"]["secrets"] = secrets;
        good["properties"]["configuration"]["secrets"]
            .as_array_mut()
            .unwrap()
            .extend(
                super::super::seed::custody::runtime::layout(BOUND_OP)
                    .map(|(_, name)| json!({"name": name, "value": "{\"field\":1}"})),
            );
        let installer = |base: &str| {
            adapter(base, vec![(id.clone(), body.clone())], None)
                .with_bound_creates(BOUND_OP)
                .unwrap()
                .with_actuator(ACTUATOR)
        };
        fn unproven<T>() -> Result<T, String> {
            Err("identity_association_unproven".to_owned())
        }
        // (why, token, identity read if any, identity asked for)
        let mut cases: Vec<(&'static str, Step, Option<Step>, _)> = unassociated()
            .into_iter()
            .map(|(why, read)| (why, jwt_token(), Some(read), mi()))
            .collect();
        let mut upper = mi();
        upper.client_id.make_ascii_uppercase();
        let mut undeclared = mi();
        undeclared.resource_id = MI_ID.replace("mi-1", "mi-2");
        cases.extend([
            ("invalid identity", jwt_token(), None, upper),
            ("undeclared identity", jwt_token(), None, undeclared),
            (
                "token without tenant",
                jwt_with(json!({"oid": ACTUATOR, "appid": PRINCIPAL})),
                None,
                mi(),
            ),
            (
                "token with a malformed tenant",
                jwt_with(json!({"oid": ACTUATOR, "appid": PRINCIPAL, "tid": "contoso"})),
                None,
                mi(),
            ),
        ]);
        for (why, token, read, identity) in cases {
            let (listener, base) = bind();
            let mut steps = vec![token, on(line("GET", &id), status(404))];
            steps.extend(read);
            let fake = serve(listener, steps);
            let arm = installer(&base);
            let delivery = arm.key_delivery(OWNER).unwrap();
            sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
            assert_eq!(associate(&delivery, &id, &identity), unproven(), "{why}");
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
                unproven(),
                "{why}"
            );
            // The one create is consumed: nothing is ever sent after.
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
                Err("writer_key_delivery_refused".into()),
                "{why}"
            );
            let seen = fake.finish();
            assert!(
                seen.iter().all(|request| !request.line.starts_with("PUT")),
                "{why}"
            );
        }
        // Never asked: the create refuses, and a later ask is too late.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = installer(&base);
        let delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            unproven()
        );
        assert_eq!(fake.finish().len(), 2);
        // Asked once only: a second read is refused, the first stands.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(line("GET", &id), status(404)),
                on(mi_line(), ok(mi_found())),
                on(line("PUT", &id), reply(201, &[], "{}")),
            ],
        );
        let arm = installer(&base);
        let delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        associate(&delivery, &id, &mi()).unwrap();
        assert_eq!(
            associate(&delivery, &id, &mi()),
            Err("writer_key_delivery_refused".into())
        );
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good)))
                .unwrap()
                .0,
            201
        );
        assert_eq!(fake.finish().len(), 4);
        // Under another actuator's token, nothing is read.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = adapter(&base, vec![(id.clone(), body.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator("88888888-0000-0000-0000-000000000000");
        let delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        assert_eq!(
            associate(&delivery, &id, &mi()),
            Err("actuator_identity_mismatch".into())
        );
        assert_eq!(fake.finish().len(), 2);
    }

    /// A token for any identity other than the proven actuator sends no PUT.
    #[test]
    fn key_delivery_sends_nothing_under_another_actuator() {
        let id = bound_app();
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = adapter(&base, vec![(id.clone(), key_body())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator("88888888-0000-0000-0000-000000000000");
        let delivery = arm.key_delivery(OWNER).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::GET, &id, None))
                .unwrap()
                .0,
            404
        );
        let good = key_put(json!([{"name": "seed-key", "value": SEED}]));
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            Err("actuator_identity_mismatch".into())
        );
        assert_eq!(fake.finish().len(), 2);
    }

    // ------------------------------------- ITEM-010 pinned successor delivery

    use super::super::seed::custody::runtime::FileProjection;

    /// Synthetic successor files of `BOUND_OP`, in mount order, their names
    /// derived independently of the adapter. Each ends in LF.
    fn successor_files() -> [FileProjection; 6] {
        let fresh = |prefix: char, filename: &str| {
            let hash =
                sha256_hex(format!("vlite.seed-successor/1\0{BOUND_OP}\0{filename}").as_bytes());
            format!("{prefix}{}-g1", &hash[..16])
        };
        let [trust, verify, control, archive, (policy, _)] =
            super::super::seed::custody::runtime::layout(BOUND_OP);
        let capacity = "writer-image-capacity.json";
        let names = [
            trust,
            verify,
            control,
            archive,
            (policy, fresh('p', policy)),
            (capacity, fresh('c', capacity)),
        ];
        let mut n = 0;
        names.map(|(filename, secret_name)| {
            n += 1;
            FileProjection {
                filename,
                secret_name,
                bytes: format!("{{\"file\":{n}}}\n").into_bytes(),
            }
        })
    }

    /// The trusted successor profile of `BOUND_OP` mounting `files`, as the
    /// successor plan renders it, and its key secret's name.
    fn successor_body(files: &[FileProjection; 6]) -> (Value, String) {
        let reference = aca::seed_key_reference(BOUND_OP).unwrap();
        let key = reference.split_once('@').unwrap().0.to_owned();
        let id = bound_app();
        let (_, name) = id.rsplit_once('/').unwrap();
        let mut args = aca::seed_launch_args(true);
        args.as_array_mut().unwrap().splice(
            ..1,
            [
                "--writer-profile",
                "disposable-v1",
                "--writer-image-root",
                "/data/writer-images",
                "--writer-image-capacity-file",
                "/run/vlite/writer-image-capacity.json",
            ]
            .map(Value::from),
        );
        args.as_array_mut()
            .unwrap()
            .push(json!("--archive-before-ack"));
        let mut env: Vec<Value> = aca::READER_PROJECTION_ENV
            .into_iter()
            .zip(["deployment-1", name, "writer", "1"])
            .map(|(k, v)| json!({"name": k, "value": v}))
            .collect();
        env.push(json!({"name": "VLITE_ENCRYPTION_KEY_HEX", "secretRef": key}));
        let projections: Vec<Value> = files
            .iter()
            .map(|f| json!({"secretRef": f.secret_name, "path": f.filename}))
            .collect();
        let body = json!({
            "location": "westus2",
            "identity": declared(),
            "properties": {
                "managedEnvironmentId": format!("{SCOPE}/managedEnvironments/env-1"),
                "configuration": {"activeRevisionsMode": "Single",
                    "ingress": {"external": false, "targetPort": 8080, "allowInsecure": false}},
                "template": {
                    "scale": {"minReplicas": 1, "maxReplicas": 1},
                    "containers": [{
                        "name": "vlite", "image": IMAGE,
                        "command": ["/usr/local/bin/vlite-server"], "args": args, "env": env,
                        "resources": {"cpu": 0.5, "memory": "1Gi"},
                        "volumeMounts": [{"volumeName": "data", "mountPath": "/data"},
                            aca::seed_token_mount(), aca::seed_runtime_mount()]
                    }],
                    "volumes": [{"name": "data", "storageType": "EmptyDir"},
                        aca::seed_token_volume(BOUND_OP).unwrap(),
                        {"name": aca::seed_runtime_mount()["volumeName"], "storageType": "Secret",
                            "secrets": projections}]
                }
            }
        });
        assert!(aca::seed_install_operation(&body).is_none());
        (body, key)
    }

    /// The eight secrets of a successor create: key, token, six files.
    fn successor_secrets(key: &str, files: &[FileProjection; 6]) -> Vec<Value> {
        let mut secrets = vec![
            json!({"name": key, "value": SEED}),
            json!({"name": aca::seed_token_name(BOUND_OP).unwrap(), "value": "f".repeat(64)}),
        ];
        secrets.extend(files.iter().map(
            |f| json!({"name": f.secret_name, "value": std::str::from_utf8(&f.bytes).unwrap()}),
        ));
        secrets
    }

    fn successor_put(body: &Value, secrets: Vec<Value>) -> Value {
        let mut sent: Value = serde_json::from_slice(&tagged(body, OWNER).unwrap()).unwrap();
        sent["properties"]["configuration"]["secrets"] = Value::Array(secrets);
        sent
    }

    fn successor_adapter(base: &str, body: &Value) -> ArmClient {
        adapter(base, vec![(bound_app(), body.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator(ACTUATOR)
    }

    /// Without a pinned successor, a successor profile (six-file runtime
    /// volume, no installer) never falls back to a key-only create, and its
    /// eight secrets are refused too. Nothing is PUT.
    #[test]
    fn key_delivery_of_an_unbound_successor_profile_sends_nothing() {
        let id = bound_app();
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = successor_adapter(&base, &body);
        let delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        let all = successor_secrets(&key, &files);
        for secrets in [vec![all[0].clone()], all[..2].to_vec(), all.clone()] {
            assert_eq!(
                sent(
                    &delivery,
                    key_request(Method::PUT, &id, Some(&successor_put(&body, secrets)))
                ),
                Err("writer_key_delivery_refused".into())
            );
        }
        assert_eq!(fake.finish().len(), 2);
    }

    /// A pinned successor's one create carries exactly the bound key, a
    /// fresh distinct token and the six pinned files byte for byte, only
    /// after an absent read and a proven identity association; nothing else.
    #[test]
    fn key_delivery_of_a_pinned_successor_sends_exactly_its_eight_secrets() {
        let id = bound_app();
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![
                jwt_token(),
                on(line("GET", &id), status(404)),
                on(mi_line(), ok(mi_found())),
                on(
                    line("PUT", &id),
                    reply(
                        201,
                        &[],
                        &bound_found(&id, Some(OWNER), PRINCIPAL).to_string(),
                    ),
                ),
            ],
        );
        let arm = successor_adapter(&base, &body);
        let mut delivery = arm.key_delivery(OWNER).unwrap();
        delivery.bind_successor(&files).unwrap();
        // Pinned once only.
        assert_eq!(
            delivery.bind_successor(&files).unwrap_err().code,
            "writer_key_delivery_refused"
        );
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        associate(&delivery, &id, &mi()).unwrap();
        let all = successor_secrets(&key, &files);
        let edit = |f: &dyn Fn(&mut Vec<Value>)| {
            let mut secrets = all.clone();
            f(&mut secrets);
            successor_put(&body, secrets)
        };
        let mut bad = vec![
            // Downgrades and partial inventories.
            edit(&|s| s.truncate(1)),
            edit(&|s| s.truncate(2)),
            edit(&|s| s.truncate(7)),
            edit(&|s| s.push(json!({"name": "x", "value": "{\"a\":1}"}))),
            // The key: renamed, not 64 lowercase hex, an extra member.
            edit(&|s| s[0]["name"] = json!("seed-key")),
            edit(&|s| s[0]["value"] = json!(SEED.to_ascii_uppercase())),
            edit(&|s| s[0]["keyVaultUrl"] = json!("https://x")),
            // The token: the key's value, not fresh hex, misnamed, swapped.
            edit(&|s| s[1]["value"] = json!(SEED)),
            edit(&|s| s[1]["value"] = json!("f".repeat(63))),
            edit(&|s| s[1]["name"] = json!("t0000000000000000-g1")),
            edit(&|s| s.swap(0, 1)),
            // Files: reordered, ref-swapped, altered, LF dropped, unexpected.
            edit(&|s| s.swap(2, 3)),
            edit(&|s| {
                let value = s[2]["value"].take();
                s[2]["value"] = s[3]["value"].take();
                s[3]["value"] = value;
            }),
            edit(&|s| s[4]["value"] = json!("{\"file\":9}\n")),
            edit(&|s| s[7]["value"] = json!("{\"file\":6}")),
            edit(&|s| s[7]["value"] = json!("{\"file\":6}\r\n")),
            edit(&|s| s[7]["name"] = json!("c0000000000000000-g1")),
            edit(&|s| s[5]["keyVaultUrl"] = json!("https://x")),
        ];
        let mut init = successor_put(&body, all.clone());
        init["properties"]["template"]["initContainers"] =
            json!([{"name": "foreign", "image": "busybox"}]);
        bad.push(init);
        for request in &bad {
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(request))),
                Err("writer_key_delivery_refused".into())
            );
        }
        let good = successor_put(&body, all.clone());
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good)))
                .unwrap()
                .0,
            201
        );
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            Err("writer_key_delivery_refused".into())
        );
        let seen = fake.finish();
        assert_eq!(seen.len(), 4);
        assert_eq!(
            serde_json::from_slice::<Value>(&seen[3].body).unwrap(),
            good
        );
    }

    #[test]
    fn successor_rechecks_pending_after_the_last_token_refresh() {
        use super::super::seed::custody::delivery::Transport;
        use std::sync::atomic::{AtomicBool, Ordering};

        let id = bound_app();
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let good = successor_put(&body, successor_secrets(&key, &files));
        let put = || key_request(Method::PUT, &id, Some(&good));
        let (listener, base) = bind();
        let valid = Arc::new(AtomicBool::new(true));
        let withdraw = valid.clone();
        let mut refresh = jwt_token();
        refresh.before_reply = Some(Box::new(move || withdraw.store(false, Ordering::SeqCst)));
        let expiry = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 120;
        let short = || {
            jwt_until(
                json!({"oid": ACTUATOR,"tid": DIRECTORY,"appid": PRINCIPAL}),
                expiry,
            )
        };
        let fake = serve(
            listener,
            vec![
                short(),
                on(line("GET", &id), status(404)),
                short(),
                on(mi_line(), ok(mi_found())),
                refresh,
            ],
        );
        let arm = successor_adapter(&base, &body);
        let mut delivery = arm.key_delivery(OWNER).unwrap();
        delivery.bind_successor(&files).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        associate(&delivery, &id, &mi()).unwrap();
        assert!(valid.load(Ordering::SeqCst));
        assert_eq!(
            delivery.send(put(), None).err().unwrap().code,
            "writer_key_delivery_refused"
        );
        let confirm = || {
            valid
                .load(Ordering::SeqCst)
                .then_some(())
                .ok_or_else(super::super::proof_refused)
        };
        assert_eq!(
            delivery.send(put(), Some(&confirm)).err().unwrap().code,
            super::super::proof_refused().code
        );
        assert_eq!(
            sent(&delivery, put()),
            Err("writer_key_delivery_refused".into())
        );
        assert_eq!(fake.finish().len(), 5);
    }

    /// A pinned successor still needs the identity association (never asked,
    /// or another subject) and the proven actuator; no PUT is sent.
    #[test]
    fn key_delivery_of_a_pinned_successor_needs_its_identity_and_actuator() {
        let id = bound_app();
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let good = successor_put(&body, successor_secrets(&key, &files));
        // Never associated.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = successor_adapter(&base, &body);
        let mut delivery = arm.key_delivery(OWNER).unwrap();
        delivery.bind_successor(&files).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            Err("identity_association_unproven".into())
        );
        assert_eq!(fake.finish().len(), 2);
        // A failed association (another client ID) refuses the create.
        for (why, read) in unassociated() {
            let (listener, base) = bind();
            let fake = serve(
                listener,
                vec![jwt_token(), on(line("GET", &id), status(404)), read],
            );
            let arm = successor_adapter(&base, &body);
            let mut delivery = arm.key_delivery(OWNER).unwrap();
            delivery.bind_successor(&files).unwrap();
            sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
            assert!(associate(&delivery, &id, &mi()).is_err(), "{why}");
            assert_eq!(
                sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
                Err("identity_association_unproven".into()),
                "{why}"
            );
            let seen = fake.finish();
            assert!(seen.iter().all(|r| !r.line.starts_with("PUT")), "{why}");
        }
        // Another actuator: nothing is PUT.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = adapter(&base, vec![(id.clone(), body.clone())], None)
            .with_bound_creates(BOUND_OP)
            .unwrap()
            .with_actuator("88888888-0000-0000-0000-000000000000");
        let mut delivery = arm.key_delivery(OWNER).unwrap();
        delivery.bind_successor(&files).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        assert_eq!(
            sent(&delivery, key_request(Method::PUT, &id, Some(&good))),
            Err("actuator_identity_mismatch".into())
        );
        assert_eq!(fake.finish().len(), 2);
    }

    /// Only the operation's exact six nonempty JSON files bind, once, before
    /// anything is dispatched; the trusted profile must mount exactly them
    /// with no init container or foreign override, and an installer or
    /// key-only profile never takes the successor branch.
    #[test]
    fn a_successor_binds_only_its_six_files_to_a_matching_profile() {
        let id = bound_app();
        let files = successor_files();
        let (body, key) = successor_body(&files);
        let fresh = || successor_files();
        let mut cases: Vec<[FileProjection; 6]> = Vec::new();
        let mut renamed = fresh();
        renamed[5].filename = "archive-policy.json";
        cases.push(renamed);
        let mut swapped = fresh();
        swapped.swap(4, 5);
        cases.push(swapped);
        let mut misnamed = fresh();
        misnamed[4].secret_name = "p0000000000000000-g1".into();
        cases.push(misnamed);
        for bytes in [
            &b""[..],
            b"not json",
            b"{}",
            b"[1]",
            b"{\"a\":1,\"a\":2}",
            b"{\"a\":\"\xff\"}",
        ] {
            let mut set = fresh();
            set[5].bytes = bytes.to_vec();
            cases.push(set);
        }
        let mut large = fresh();
        large[0].bytes = format!(
            "{{\"a\":\"{}\"}}",
            "x".repeat(crate::server::gateway_trust::MAX_CONFIG_BYTES as usize)
        )
        .into_bytes();
        cases.push(large);
        let arm = successor_adapter("http://127.0.0.1:9", &body);
        for set in &cases {
            let mut delivery = arm.key_delivery(OWNER).unwrap();
            assert_eq!(
                delivery.bind_successor(set).unwrap_err().code,
                "writer_key_delivery_refused"
            );
            // A refused bind pins nothing: the exact set still binds.
            delivery.bind_successor(&files).unwrap();
        }
        // After any dispatch, nothing binds.
        let (listener, base) = bind();
        let fake = serve(
            listener,
            vec![jwt_token(), on(line("GET", &id), status(404))],
        );
        let arm = successor_adapter(&base, &body);
        let mut delivery = arm.key_delivery(OWNER).unwrap();
        sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
        assert_eq!(
            delivery.bind_successor(&files).unwrap_err().code,
            "writer_key_delivery_refused"
        );
        fake.finish();

        // Profiles that are not exactly the pinned successor refuse its
        // eight secrets and the key alone.
        let profile = |edit: &dyn Fn(&mut Value)| {
            let mut body = body.clone();
            edit(&mut body);
            body
        };
        let mut other = fresh();
        other[5].secret_name = "c0000000000000000-g1".into();
        let (installer, _) = installer_body();
        let profiles = [
            // Ref-swapped and unexpected runtime files.
            profile(&|b| {
                let secrets = &mut b["properties"]["template"]["volumes"][2]["secrets"];
                let first = secrets[0]["path"].take();
                secrets[0]["path"] = secrets[1]["path"].take();
                secrets[1]["path"] = first;
            }),
            successor_body(&other).0,
            profile(&|b| {
                b["properties"]["template"]["volumes"][2]["secrets"][5]["path"] =
                    json!("../capacity.json")
            }),
            // A generated successor never selects a custom profile or
            // declares its own ephemeral storage allowance.
            profile(&|b| b["properties"]["workloadProfileName"] = json!("D4")),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["resources"]["ephemeralStorage"] =
                    json!("2Gi")
            }),
            // An init container, an extra or literal env override.
            profile(&|b| {
                b["properties"]["template"]["initContainers"] =
                    json!([{"name": "foreign", "image": "busybox"}])
            }),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["env"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "VLITE_X", "value": "1"}))
            }),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["env"][4] =
                    json!({"name": "VLITE_ENCRYPTION_KEY_HEX", "value": SEED})
            }),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["env"][2]["value"] = json!("reader")
            }),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["args"][5] =
                    json!("/tmp/writer-image-capacity.json")
            }),
            profile(&|b| {
                b["properties"]["template"]["containers"][0]["volumeMounts"][2]["mountPath"] =
                    json!("/tmp")
            }),
            installer,
            key_body(),
        ];
        for profile in profiles {
            let (listener, base) = bind();
            let fake = serve(
                listener,
                vec![jwt_token(), on(line("GET", &id), status(404))],
            );
            let arm = successor_adapter(&base, &profile);
            let mut delivery = arm.key_delivery(OWNER).unwrap();
            delivery.bind_successor(&files).unwrap();
            sent(&delivery, key_request(Method::GET, &id, None)).unwrap();
            let all = successor_secrets(&key, &files);
            for secrets in [
                all.clone(),
                vec![all[0].clone()],
                vec![json!({"name": "seed-key", "value": SEED})],
            ] {
                assert_eq!(
                    sent(
                        &delivery,
                        key_request(Method::PUT, &id, Some(&successor_put(&profile, secrets)))
                    ),
                    Err("writer_key_delivery_refused".into()),
                    "{profile}"
                );
            }
            assert_eq!(fake.finish().len(), 2);
        }
    }
}
