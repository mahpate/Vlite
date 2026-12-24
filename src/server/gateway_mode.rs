//! Gateway mode (feature-aca-ha ITEM-014/015/016): `vlite-server gateway
//! --config <json>`, plus the `gateway-keygen` and `control-state` commands
//! that make its inputs.
//!
//! A gateway opens no database. Every request is authorized from one fresh
//! control-state snapshot (`control_state::Feed`): authenticate a `vlk_`
//! tenant credential, classify the operation (`gateway::classify`, unmapped
//! routes refused), apply the same scoped-credential rule as a backend for
//! the routed tenant's lineage, take one request from this replica's share
//! of the credential's rate limit (`gateway::replica_share`), and only then
//! forward to that tenant's writer or opted-in reader (`gateway::route_target`)
//! with a principal envelope signed for the record's audience and snapshot generation
//! `A`. The backend (`gateway_trust`) re-verifies all of it independently.
//!
//! Forwarding keeps the method, path, query, body and status; the caller's
//! `Authorization`, `Cookie`, principal, proxy, forwarding and hop-by-hop
//! headers (and any a `Connection` header nominates) are dropped. Request
//! bodies are bounded (`max_request_bytes`), responses are streamed, the
//! upstream client follows no redirect and uses no proxy, and the upstream
//! URL is the record's origin plus the caller's validated path.
//! `upstream_timeout_ms` bounds connecting, waiting for the response head and
//! each wait for the next piece of a streamed body, in either direction; it
//! is not a limit on the whole request or response. A request body that
//! stalls is `408 request_body_timeout` with nothing sent, and a client that
//! stops reading a response loses it, so neither holds an in-flight slot
//! indefinitely. Reader failures before a response head, 503s, and lineage
//! or binding-generation mismatches fall back to the writer once. Writes are
//! retried only after the backend's typed, pre-execution `envelope_stale`
//! refusal: refresh control state, reauthorize and remint, exactly once.
//! A connection failure after a write may have been sent is
//! `502 write_outcome_unknown` (`gateway::ambiguous_write`).
//! Before every send, a writer fallback included, the feed must still be
//! fresh at the generation that admitted the request; otherwise, for example
//! after a slow request body or reader, it is `503 control_state_stale`
//! with nothing more sent and nothing reminted.
//!
//! Past `drain_timeout_ms` at shutdown every request still running is
//! cancelled: one not yet sent is `503 draining`, a sent write is
//! `502 write_outcome_unknown`, a sent read is `503 draining`, and a
//! streaming response ends with an error; nothing is retried or re-routed.
//!
//! With a `dashboard` block (OD-004), a gateway also serves the dashboard,
//! password sign-in and cookie sessions for tenant editor and viewer
//! accounts (`users::gateway_session`): a cookie request without an
//! `Authorization` header is authorized as its signed-in user's scoped grant
//! and forwarded like a credential's, with the principal `user:<id>`.
//! Sign-in has its own slots (`LOGIN_SLOTS`) instead of an in-flight one, and
//! its body must arrive whole within `upstream_timeout_ms`.
//! Without the block those routes stay unserved, and a cookie is never read.
//!
//! Not yet: super-admin operations through a gateway (OD-012). Dedicated
//! responses require a valid epoch stamp checked against the freshest usable
//! same-lineage directory before streaming; an epoch refusal is final, with
//! no retry or writer fallback.
//!
//! Synthetic qualification may explicitly set process-wide `read_policy` to
//! `reader_only_qualification`: authenticated backend reads require an opted-in
//! reader on a distinct origin and never fall back to the writer. Absent or
//! `normal` preserves the usual single writer fallback.
//!
//! ITEM-010, synthetic ledger-observed launches only: a distinct trailing
//! `--require-gateway-config-pin`, accepted only directly after
//! `--require-reader-only-qualification`, requires `VLITE_GATEWAY_CONFIG_SHA256`
//! to be the lowercase hex SHA-256 of the configuration file's exact bytes,
//! compared on the bytes read before they are parsed. It binds the
//! configuration file only, never the key, bundle or target files it names,
//! and proves nothing about execution. The variable without the flag is
//! refused, and no digest is logged or echoed.

use super::control_state::{self, Feed, Snapshot, Source};
use super::gateway::{self, Operation, RouteRefusal};
use super::gateway_trust::{MAX_CONFIG_BYTES, MAX_MS, read_bounded};
use super::principal_envelope::{self, GatewayKeyBundle, Signer};
use super::users::gateway_session::{self, GatewaySessions, MAX_LOGIN_BYTES};
use super::*;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::HeaderName;
use std::collections::HashMap;
use std::ffi::OsString;
use std::future::{Future, IntoFuture};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const GATEWAY_USAGE: &str = "vlite-server gateway --config <json> [--require-reader-only-qualification [--require-gateway-config-pin]]";
/// ITEM-010, synthetic ledger-observed launches only: the lowercase hex
/// SHA-256 of the configuration file's exact bytes. Required by
/// `--require-gateway-config-pin` and refused without it.
const CONFIG_PIN_ENV: &str = "VLITE_GATEWAY_CONFIG_SHA256";
const KEYGEN_USAGE: &str = "vlite-server gateway-keygen --kid <kid> --generation <n> --signing-key-out <new-file> --public-bundle-out <new-file>";
const CONTROL_USAGE: &str = "vlite-server control-state publish|update --target-file <json> --object <name> [--shared-key-file <path>] --admin-dir <dir> [--directory-file <json>] [update only, at most one of: --revoke-credential <id> | --suspend-tenant <id> | --resume-tenant <id> | --reimport-if-generation <n>]";
/// A signing seed file is 43 base64url characters; allow whitespace.
const MAX_SEED_FILE_BYTES: u64 = 1024;
const MAX_IN_FLIGHT: usize = 65_536;
const MAX_BUCKETS: usize = 1_000_000;
/// After the drain deadline: how long graceful HTTP connections get to settle
/// after cancellation, and separately how long the control-state poller gets to
/// stop before it is left to finish its read on its own.
const SHUTDOWN_SETTLE: Duration = Duration::from_secs(1);
/// Dashboard sign-ins a replica handles at once, outside `max_in_flight`;
/// more than the password hashing permits, so a slow body cannot idle them.
const LOGIN_SLOTS: usize = 16;

/// Process-wide, synthetic qualification only; never selected by a request.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String")]
enum ReadPolicy {
    #[default]
    Normal,
    ReaderOnlyQualification,
}

impl TryFrom<String> for ReadPolicy {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "normal" => Ok(Self::Normal),
            "reader_only_qualification" => Ok(Self::ReaderOnlyQualification),
            _ => Err("read_policy must be normal or reader_only_qualification"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GatewayFile {
    bind: SocketAddr,
    /// A non-loopback `bind` must be explicitly allowed.
    #[serde(default)]
    allow_remote: bool,
    pub(super) control_state: Source,
    s_ctl_ms: u64,
    poll_interval_ms: u64,
    /// The replica maximum each credential limit is divided by.
    pub(super) max_replicas: u32,
    pub(super) envelope_lifetime_ms: u64,
    public_key_bundle_file: PathBuf,
    signing_key_file: PathBuf,
    active_kid: String,
    /// How long `/ready` reports draining before the listener closes.
    readiness_propagation_ms: u64,
    /// Bound on in-flight requests finishing after the listener closed;
    /// requests still running then are cancelled.
    drain_timeout_ms: u64,
    max_request_bytes: usize,
    max_in_flight: usize,
    upstream_timeout_ms: u64,
    /// Bound on per-credential edge rate-limit buckets.
    max_buckets: usize,
    /// OD-004: dashboard sign-in and sessions for tenant accounts.
    #[serde(default)]
    dashboard: Option<gateway_session::DashboardFile>,
    #[serde(default)]
    read_policy: ReadPolicy,
}

fn invalid(detail: impl std::fmt::Display) -> String {
    format!("gateway_config_invalid: {detail}")
}

/// One fixed refusal for every pin failure; it never echoes a value.
fn config_pin_refused() -> String {
    invalid(format_args!(
        "{CONFIG_PIN_ENV} must be set exactly when --require-gateway-config-pin is, \
         to the lowercase hex SHA-256 of the configuration file's exact bytes"
    ))
}

/// The pin a `--require-gateway-config-pin` launch requires: 64 lowercase
/// hex digits. Present without the flag, it is refused, never ignored.
fn config_pin(value: Option<OsString>, required: bool) -> Result<Option<String>, String> {
    match (value.map(OsString::into_string), required) {
        (None, false) => Ok(None),
        (Some(Ok(pin)), true)
            if pin.len() == 64
                && pin
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
        {
            Ok(Some(pin))
        }
        _ => Err(config_pin_refused()),
    }
}

/// A validated gateway configuration with its signer and dashboard
/// sessions; nothing contacted.
pub(super) struct Settings {
    pub(super) file: GatewayFile,
    pub(super) signer: Signer,
    pub(super) dashboard: Option<GatewaySessions>,
}

pub(super) fn read_config(path: &Path) -> Result<Settings, String> {
    read_pinned_config(path, None)
}

/// With a `pin`, the bounded bytes read are hashed and compared before they
/// are parsed or any file they name is opened; those same bytes are parsed.
fn read_pinned_config(path: &Path, pin: Option<&str>) -> Result<Settings, String> {
    let bytes = read_bounded(path, MAX_CONFIG_BYTES, "gateway config").map_err(invalid)?;
    if pin.is_some_and(|pin| hex(&Sha256::digest(&bytes)) != pin) {
        return Err(config_pin_refused());
    }
    let file: GatewayFile = serde_json::from_slice(&bytes).map_err(invalid)?;
    file.control_state.validate().map_err(invalid)?;
    for (name, value) in [
        ("s_ctl_ms", file.s_ctl_ms),
        ("poll_interval_ms", file.poll_interval_ms),
        ("envelope_lifetime_ms", file.envelope_lifetime_ms),
        ("readiness_propagation_ms", file.readiness_propagation_ms),
        ("drain_timeout_ms", file.drain_timeout_ms),
        ("upstream_timeout_ms", file.upstream_timeout_ms),
    ] {
        if value > MAX_MS {
            return Err(invalid(format!("{name} must be at most {MAX_MS}")));
        }
        if value == 0 && name != "readiness_propagation_ms" {
            return Err(invalid(format!("{name} must be positive")));
        }
    }
    if file.poll_interval_ms >= file.s_ctl_ms {
        return Err(invalid("poll_interval_ms must be below s_ctl_ms"));
    }
    if file.max_replicas == 0 {
        return Err(invalid("max_replicas must be positive"));
    }
    if !(1..=MAX_JSON_BYTES).contains(&file.max_request_bytes) {
        return Err(invalid(format!(
            "max_request_bytes must be 1..={MAX_JSON_BYTES}"
        )));
    }
    if !(1..=MAX_IN_FLIGHT).contains(&file.max_in_flight) {
        return Err(invalid(format!(
            "max_in_flight must be 1..={MAX_IN_FLIGHT}"
        )));
    }
    if !(1..=MAX_BUCKETS).contains(&file.max_buckets) {
        return Err(invalid(format!("max_buckets must be 1..={MAX_BUCKETS}")));
    }
    if !file.allow_remote && !file.bind.ip().is_loopback() {
        return Err(invalid(
            "bind must be a loopback address unless allow_remote is true",
        ));
    }
    let bundle = read_bounded(
        &file.public_key_bundle_file,
        MAX_CONFIG_BYTES,
        "public key bundle",
    )
    .map_err(invalid)?;
    let mut text = read_bounded(&file.signing_key_file, MAX_SEED_FILE_BYTES, "signing key")
        .map_err(invalid)?;
    let seed = std::str::from_utf8(&text)
        .map_err(|_| "invalid signing material")
        .and_then(principal_envelope::decode_seed);
    text.fill(0);
    let mut seed = seed.map_err(invalid)?;
    let signer = Signer::from_gateway_bundle(GatewayKeyBundle::new(
        &bundle,
        &file.active_kid,
        Some(&seed[..]),
    ));
    seed.fill(0);
    let signer = signer.map_err(invalid)?;
    let dashboard = file
        .dashboard
        .as_ref()
        .map(|dashboard| dashboard.load(file.bind.ip().is_loopback()))
        .transpose()
        .map_err(invalid)?;
    Ok(Settings {
        file,
        signer,
        dashboard,
    })
}

/// Runs a gateway until `shutdown` resolves, then drains: `/ready` answers
/// 503 `draining` for `readiness_propagation_ms` while the listener still
/// serves, the listener closes, in-flight requests get `drain_timeout_ms`
/// and are then cancelled (at most `SHUTDOWN_SETTLE` more to flush responses),
/// and the control-state poller stops (at most `SHUTDOWN_SETTLE`).
pub async fn run_gateway(
    args: Vec<OsString>,
    shutdown: impl Future<Output = std::io::Result<()>> + Send,
) -> Result<(), String> {
    const REQUIRE: &str = "--require-reader-only-qualification";
    // ITEM-010: only directly after the strict flag, so an older binary
    // refuses the launch instead of ignoring the pin variable.
    const PIN: &str = "--require-gateway-config-pin";
    let config =
        |flag: &OsString, path: &OsString| flag == "--config" && path != REQUIRE && path != PIN;
    let (path, require_reader_only, require_pin) = match args.as_slice() {
        [flag, path] if config(flag, path) => (PathBuf::from(path), false, false),
        [flag, path, policy] if config(flag, path) && policy == REQUIRE => {
            (PathBuf::from(path), true, false)
        }
        [flag, path, policy, pin] if config(flag, path) && policy == REQUIRE && pin == PIN => {
            (PathBuf::from(path), true, true)
        }
        _ => return Err(format!("invalid_arguments: usage: {GATEWAY_USAGE}")),
    };
    let pin = config_pin(std::env::var_os(CONFIG_PIN_ENV), require_pin)?;
    let secret_projection = super::secret_projection::SecretProjection::from_env()?;
    if let Some(projection) = &secret_projection {
        projection.require_role("gateway")?;
    }
    let Settings {
        file,
        signer,
        dashboard,
    } = read_pinned_config(&path, pin.as_deref())?;
    if require_reader_only && file.read_policy != ReadPolicy::ReaderOnlyQualification {
        return Err(invalid(
            "this launch requires read_policy reader_only_qualification",
        ));
    }
    let upstream = Duration::from_millis(file.upstream_timeout_ms);
    // No client-wide `timeout`: reqwest would count it from the connect to
    // the end of the body and cut a long streamed response short. A connect
    // failure still proves nothing was sent; the other deadlines are applied
    // per phase in `forward`.
    let client = reqwest::Client::builder()
        .connect_timeout(upstream)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| format!("gateway_start_failed: upstream client: {error}"))?;
    let (source, s_ctl, poll) = (
        file.control_state.clone(),
        file.s_ctl_ms,
        file.poll_interval_ms,
    );
    // One confirmed read before the listener binds; then poll.
    let feed = tokio::task::spawn_blocking(move || -> Result<Arc<Feed>, String> {
        let objects = source
            .connect()
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        let feed = Arc::new(Feed::new(objects, s_ctl, poll).map_err(invalid)?);
        feed.poll_once()
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        feed.start(|_| {})
            .map_err(|error| format!("gateway_start_failed: poller: {error}"))?;
        Ok(feed)
    })
    .await
    .map_err(|error| format!("gateway_start_failed: {error}"))??;
    let listener = match tokio::net::TcpListener::bind(file.bind).await {
        Ok(listener) => listener,
        Err(error) => {
            stop_feed(&feed).await;
            return Err(format!("gateway_start_failed: bind: {error}"));
        }
    };
    let address = listener
        .local_addr()
        .map_err(|error| format!("gateway_start_failed: {error}"))?;
    let keys = signer.metadata().clone();
    let gateway = Arc::new(Gateway {
        feed: feed.clone(),
        signer,
        client,
        upstream_timeout: upstream,
        draining: AtomicBool::new(false),
        cancel: tokio::sync::watch::Sender::new(false),
        in_flight: Arc::new(Semaphore::new(file.max_in_flight)),
        login_slots: Arc::new(Semaphore::new(LOGIN_SLOTS)),
        buckets: Buckets::new(file.max_buckets),
        max_request_bytes: file.max_request_bytes,
        envelope_lifetime_ms: file.envelope_lifetime_ms,
        max_replicas: file.max_replicas,
        read_policy: file.read_policy,
        dashboard,
        secret_projection,
    });
    let router = router(gateway.clone());
    let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        let _ = stop_rx.wait_for(|stop| *stop).await;
    });
    let mut server = tokio::spawn(server.into_future());
    log_stderr(
        "info",
        "gateway",
        json!({"event":"gateway_started","address":address.to_string(),
            "generation":feed.current().map(|snapshot| snapshot.generation()).ok(),
            "key_generation":keys.generation,"active_kid":keys.active_kid,"kids":keys.kids,
            "max_replicas":file.max_replicas,"dashboard":gateway.dashboard.is_some(),
            "dashboard_session_kids":gateway.dashboard.as_ref().map(|sessions| sessions.kids()),
            "write_capacity":"gateway replicas add no write capacity and are not writer HA: \
                each tenant has one writer"})
        .to_string(),
    );
    println!("LISTENING http://{address}");
    use std::io::Write as _;
    let _ = std::io::stdout().flush();

    let mut outcome = Ok(());
    tokio::select! {
        signal = shutdown => {
            if let Err(error) = signal {
                outcome = Err(format!("signal handling failed: {error}"));
            }
            gateway.draining.store(true, Ordering::SeqCst);
            log_stderr(
                "info",
                "gateway",
                json!({"event":"draining","propagation_ms":file.readiness_propagation_ms})
                    .to_string(),
            );
            tokio::time::sleep(Duration::from_millis(file.readiness_propagation_ms)).await;
            let _ = stop_tx.send(true);
            if let Err(error) = drain_server(
                &mut server,
                &gateway.cancel,
                Duration::from_millis(file.drain_timeout_ms),
                SHUTDOWN_SETTLE,
            ).await {
                outcome = Err(error);
            }
        }
        served = &mut server => {
            outcome = Err(match served {
                Ok(Ok(())) => "gateway_serve_failed: the listener stopped".to_owned(),
                Ok(Err(error)) => format!("gateway_serve_failed: {error}"),
                Err(error) => format!("gateway_serve_failed: {error}"),
            });
        }
    }
    stop_feed(&feed).await;
    log_stderr(
        "info",
        "gateway",
        json!({"event":"server_shutdown"}).to_string(),
    );
    outcome
}

async fn drain_server(
    server: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    cancel: &tokio::sync::watch::Sender<bool>,
    drain: Duration,
    settle: Duration,
) -> Result<(), String> {
    let result = match tokio::time::timeout(drain, &mut *server).await {
        Ok(result) => Some(result),
        Err(_) => {
            let settled = cancel_and_settle(server, cancel, settle).await;
            log_stderr(
                "warn",
                "gateway",
                json!({"event":"drain_timeout","drain_timeout_ms":drain.as_millis(),
                    "settled":matches!(settled, Some(Ok(Ok(()))))})
                .to_string(),
            );
            settled
        }
    };
    // A clean HTTP drain can precede a pump delivering End. Do not cancel it:
    // a dropped relay ends its send, and each upstream/send wait is idle-bound.
    match result {
        Some(Ok(Ok(()))) | None => Ok(()),
        Some(Ok(Err(error))) => Err(format!("gateway_serve_failed: {error}")),
        Some(Err(error)) => Err(format!("gateway_serve_failed: {error}")),
    }
}

async fn cancel_and_settle(
    server: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    cancel: &tokio::sync::watch::Sender<bool>,
    settle: Duration,
) -> Option<Result<std::io::Result<()>, tokio::task::JoinError>> {
    cancel.send_replace(true);
    // Released handler permits do not prove that HTTP responses were flushed.
    match tokio::time::timeout(settle, &mut *server).await {
        Ok(result) => Some(result),
        Err(_) => {
            server.abort();
            None
        }
    }
}

/// Stops the poll thread, waiting at most `settle` for a read in progress;
/// past that the thread is left to end after its read.
async fn stop_feed_within(feed: &Feed, settle: Duration) {
    let Some(thread) = feed.begin_stop() else {
        return;
    };
    let deadline = Instant::now() + settle;
    while !thread.is_finished() {
        if Instant::now() >= deadline {
            log_stderr(
                "warn",
                "gateway",
                json!({"event":"poller_stop_timeout","settle_ms":settle.as_millis() as u64})
                    .to_string(),
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let _ = thread.join();
}

async fn stop_feed(feed: &Feed) {
    stop_feed_within(feed, SHUTDOWN_SETTLE).await;
}

/// Resolves once `cancel` is set; never if its sender is gone.
async fn cancelled(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if cancel.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

struct Gateway {
    feed: Arc<Feed>,
    signer: Signer,
    client: reqwest::Client,
    /// Bounds connecting and waiting for the response head, then each wait
    /// for the next piece of a request or streamed response body.
    upstream_timeout: Duration,
    draining: AtomicBool,
    /// Set when the drain deadline passes: every request still running ends.
    cancel: tokio::sync::watch::Sender<bool>,
    in_flight: Arc<Semaphore>,
    /// Sign-ins in progress, apart from `in_flight` (`LOGIN_SLOTS`).
    login_slots: Arc<Semaphore>,
    buckets: Buckets,
    max_request_bytes: usize,
    envelope_lifetime_ms: u64,
    max_replicas: u32,
    read_policy: ReadPolicy,
    /// OD-004 dashboard sign-in; `None` without a `dashboard` block.
    dashboard: Option<GatewaySessions>,
    /// Value-free witness of the mounted HA secret files, reported by
    /// `/ready`; `None` without the `VLITE_HA_PROJECTION_*` binding.
    secret_projection: Option<super::secret_projection::SecretProjection>,
}

async fn handle(State(gateway): State<Arc<Gateway>>, request: Request) -> Response {
    // Sign-in refusals, like its answers, are never stored by a browser or
    // proxy.
    let auth = request.uri().path().starts_with("/v1/auth/");
    match gateway.forward(request).await {
        Ok(response) => response,
        Err(error) => {
            let mut response = error.into_response();
            if auth {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
            }
            response
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn installer_gateway(
    feed: Arc<Feed>,
    client: reqwest::Client,
    signer: Signer,
) -> Router {
    let mut gateway = tests::gateway_on(feed, None);
    let config = Arc::get_mut(&mut gateway).unwrap();
    config.client = client;
    config.signer = signer;
    config.upstream_timeout = Duration::from_secs(10);
    router(gateway)
}

/// The gateway's HTTP surface: everything goes through `forward`, except the
/// dashboard's static assets when a `dashboard` block is configured.
fn router(gateway: Arc<Gateway>) -> Router {
    let routes = if gateway.dashboard.is_some() {
        super::dashboard_routes()
    } else {
        Router::new()
    };
    routes
        .fallback(handle)
        .method_not_allowed_fallback(handle)
        .with_state(gateway)
}

fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "route not found")
}

fn unauthorized(dashboard: bool) -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        if dashboard {
            "a tenant API credential (Bearer vlk_...) or a dashboard session cookie is required"
        } else {
            "a tenant API credential (Bearer vlk_...) is required"
        },
    )
}

impl Gateway {
    /// Before each send, the reader's and a writer fallback alike: the feed
    /// must still be fresh and at the generation that admitted the request.
    /// An expired or superseded snapshot is `503 control_state_stale`; the
    /// request is never reminted from the newer one, so nothing is sent.
    fn still_admitted(&self, admitted: &Snapshot) -> Result<(), ApiError> {
        if self.feed.current()?.generation() == admitted.generation() {
            return Ok(());
        }
        Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "control_state_stale",
            "control state changed since this request was admitted; retry the request",
        ))
    }

    /// Checks a backend's epoch stamp, in headers already filtered by
    /// `response_headers`, against the higher of the dispatched epoch and the
    /// tenant's current record. A route without an epoch always passes.
    fn check_epoch(
        &self,
        tenant: &str,
        target: &gateway::Target,
        headers: &HeaderMap,
    ) -> Result<(), gateway::EpochRefusal> {
        let Some(dispatched) = target.epoch else {
            return Ok(());
        };
        let current = self
            .feed
            .current()
            .map_err(|_| gateway::EpochRefusal::Stale)?;
        let record = current
            .record_for(tenant)
            .filter(|record| record.lineage == target.lineage)
            .ok_or(gateway::EpochRefusal::Stale)?;
        let expected = dispatched.max(record.epoch.unwrap_or(dispatched));
        gateway::check_epoch(Some(expected), gateway::stamped_epoch(headers))
    }

    fn ready(&self) -> Result<Value, ApiError> {
        if self.draining.load(Ordering::SeqCst) {
            return Err(gateway_trust::draining());
        }
        let snapshot = self.feed.current()?;
        let mut body = json!({"status":"ready","generation":snapshot.generation()});
        if let Some(projection) = &self.secret_projection
            && let Some(report) = projection.ready_report()?
        {
            body["secret_projection"] = report;
        }
        Ok(body)
    }

    /// `POST /v1/auth/login` under one of `LOGIN_SLOTS`: the checks that
    /// need no body first, then the body, read whole within
    /// `upstream_timeout` (not per piece, so trickling cannot stretch it).
    async fn login(
        &self,
        sessions: &GatewaySessions,
        headers: &HeaderMap,
        body: Body,
    ) -> Result<Response, ApiError> {
        sessions.admit_login(headers)?;
        if declared_length(headers).is_some_and(|length| length > MAX_LOGIN_BYTES as u64) {
            return Err(too_large(MAX_LOGIN_BYTES));
        }
        let _slot = self.login_slots.clone().try_acquire_owned().map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded",
                "too many sign-ins in progress; retry later",
            )
        })?;
        let mut cancel = self.cancel.subscribe();
        let body = tokio::select! {
            biased;
            () = cancelled(&mut cancel) => {
                return Err(drain_cancelled("login_body", Operation::Read, false));
            }
            body = tokio::time::timeout(
                self.upstream_timeout,
                receive_body(body, MAX_LOGIN_BYTES, self.upstream_timeout),
            ) => body.map_err(|_| body_timeout())??,
        };
        let snapshot = self.feed.current()?;
        sessions.login(headers, &body, &snapshot).await
    }

    async fn forward(self: Arc<Self>, request: Request) -> Result<Response, ApiError> {
        self.forward_attempt(request, false).await
    }

    async fn forward_attempt(
        self: Arc<Self>,
        request: Request,
        refreshed: bool,
    ) -> Result<Response, ApiError> {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path();
        if path == "/health" || path == "/ready" {
            if !matches!(parts.method, Method::GET | Method::HEAD) {
                return Err(ApiError::new(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "method not allowed",
                ));
            }
            let body = if path == "/health" {
                json!({"status":"ok"})
            } else {
                self.ready()?
            };
            return Ok(Json(body).into_response());
        }
        // Sign-in takes its own slots, before `in_flight`: a browser that
        // trickles or stalls a login body never costs API traffic a slot.
        if let Some(sessions) = &self.dashboard
            && parts.method == Method::POST
            && path == "/v1/auth/login"
        {
            return self.login(sessions, &parts.headers, body).await;
        }
        let permit = self.in_flight.clone().try_acquire_owned().map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "overloaded",
                "too many requests in flight; retry later",
            )
        })?;
        if !safe_path(path) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                "the path has dot, encoded-separator or backslash segments",
            ));
        }
        let classification =
            gateway::classify(&parts.method, path).map_err(|refusal| match refusal {
                gateway::Refusal::UnknownRoute => not_found(),
                gateway::Refusal::MethodNotAllowed => ApiError::new(
                    StatusCode::METHOD_NOT_ALLOWED,
                    "method_not_allowed",
                    "method not allowed",
                ),
            })?;
        // Sign-in and sessions are answered here, never forwarded; without a
        // `dashboard` block the public routes stay unserved. `config` and
        // `login` are always answered here; for the other session routes a
        // request with an Authorization header is an API request and is
        // forwarded as one.
        let cookies = self
            .dashboard
            .as_ref()
            .filter(|_| !parts.headers.contains_key(header::AUTHORIZATION));
        if let Some(sessions) = &self.dashboard {
            match classification.template {
                "/v1/auth/config" => return Ok(sessions.config()),
                "/v1/auth/login" => return self.login(sessions, &parts.headers, body).await,
                _ => {}
            }
        }
        if let Some(sessions) = cookies {
            match classification.template {
                "/v1/auth/logout" => return sessions.logout(&parts.headers),
                "/v1/auth/session" => {
                    let snapshot = self.feed.current()?;
                    let now = admin::now_ms() as u64;
                    return Ok(sessions.session(&parts.headers, &snapshot, now));
                }
                "/v1/auth/password" => {
                    let snapshot = self.feed.current()?;
                    let now = admin::now_ms() as u64;
                    return Ok(sessions.password(&parts.headers, &snapshot, now));
                }
                _ => {}
            }
        }
        if classification.public {
            return Err(not_found());
        }
        // Local time is sampled after the feed is read.
        let snapshot = self.feed.current()?;
        let now = admin::now_ms() as u64;
        let (grant, refresh) = match (tenant_bearer(&parts.headers), cookies) {
            (Some(token), _) => (snapshot.authenticate(token, now)?, None),
            (None, Some(sessions)) if sessions.presented(&parts.headers).is_some() => {
                match sessions.resolve(&parts.method, &parts.headers, &snapshot, now) {
                    Ok(resolved) => (resolved.grant, resolved.refresh),
                    Err(refused) => return Ok(*refused),
                }
            }
            _ => return Err(unauthorized(self.dashboard.is_some())),
        };
        let tenant = grant
            .tenant_id
            .as_deref()
            .ok_or_else(|| RouteRefusal::NoTenant.error())?;
        let record = snapshot
            .record_for(tenant)
            .ok_or_else(|| RouteRefusal::NoRecord.error())?;
        let template = classification.template;
        let legacy = !template.contains("{collection}") && !template.starts_with("/v1/imports");
        super::authorize_scoped(
            &grant,
            Some(record.lineage),
            classification.need,
            legacy,
            false,
        )?;
        if let Some(limit) = grant.requests_per_second
            && !refreshed
        {
            let share = gateway::replica_share(limit, self.max_replicas).map_err(|_| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "rate_limit_share_below_one",
                    "the credential's request rate divided by the gateway replica maximum is below one request a second",
                )
            })?;
            self.buckets.take(&grant.id, share, Instant::now())?;
        }
        let mut target = gateway::route_target(classification, &grant, &snapshot)
            .map_err(RouteRefusal::error)?;
        let strict_read = self.read_policy == ReadPolicy::ReaderOnlyQualification
            && target.operation == Operation::Read;
        if strict_read {
            require_qualification_reader(&target)?;
        }
        if declared_length(&parts.headers)
            .is_some_and(|length| length > self.max_request_bytes as u64)
        {
            return Err(too_large(self.max_request_bytes));
        }
        let mut cancel = self.cancel.subscribe();
        let body = tokio::select! {
            biased;
            () = cancelled(&mut cancel) => {
                return Err(drain_cancelled("request_body", target.operation, false));
            }
            body = receive_body(body, self.max_request_bytes, self.upstream_timeout) => body?,
        };
        // The reason for a writer fallback, logged only once that attempt has
        // passed the drain and freshness checks and is about to be dispatched.
        let mut fallback = None;
        let upstream = loop {
            if *cancel.borrow() {
                return Err(drain_cancelled("dispatch", target.operation, false));
            }
            self.still_admitted(&snapshot)?;
            let url = upstream_url(&target.endpoint, &parts.uri)?;
            let envelope = gateway::mint(
                &self.signer,
                &target,
                &grant,
                snapshot.generation(),
                admin::now_ms() as u64,
                self.envelope_lifetime_ms,
            )
            .map_err(super::internal)?;
            let mut headers = request_headers(&parts.headers);
            headers.insert(
                HeaderName::from_static(principal_envelope::HEADER),
                envelope.parse().map_err(super::internal)?,
            );
            if let Some(code) = fallback.take() {
                log_stderr(
                    "warn",
                    "gateway",
                    json!({"event":"gateway_reader_fallback","code":code}).to_string(),
                );
            }
            let sent = dispatch(
                self.client
                    .request(parts.method.clone(), url)
                    .headers(headers)
                    .body(body.clone())
                    .send(),
                self.upstream_timeout,
                &mut cancel,
                target.operation,
            )
            .await?;
            let (delivery, failure) = match sent {
                Ok(Ok(upstream)) => {
                    if upstream.status() == StatusCode::UNAUTHORIZED {
                        // Refusal::error emits a small, fixed-length JSON error.
                        // An untyped, incomplete or unbounded response proves
                        // nothing about whether the backend executed a write.
                        if upstream.content_length().is_some_and(|len| len <= 4096)
                            && upstream
                                .headers()
                                .get(header::CONTENT_TYPE)
                                .is_some_and(|value| value.as_bytes() == b"application/json")
                        {
                            let headers = response_headers(upstream.headers());
                            let bytes = dispatch(
                                upstream.bytes(),
                                self.upstream_timeout,
                                &mut cancel,
                                target.operation,
                            )
                            .await?
                            .map_err(|_| upstream_failure(false, true, target.operation))?
                            .map_err(|error| {
                                upstream_failure(false, error.is_timeout(), target.operation)
                            })?;
                            let stale = principal_envelope::is_stale_rejection(&bytes);
                            if stale && !refreshed {
                                let feed = self.feed.clone();
                                let poll = tokio::task::spawn_blocking(move || feed.poll_once());
                                tokio::select! {
                                    biased;
                                    () = cancelled(&mut cancel) => {
                                        return Err(drain_cancelled("control_refresh", target.operation, false));
                                    }
                                    result = tokio::time::timeout(self.upstream_timeout, poll) => {
                                        result.map_err(|_| ApiError::new(
                                            StatusCode::SERVICE_UNAVAILABLE,
                                            "control_state_refresh_timeout",
                                            "control state refresh timed out",
                                        ))?.map_err(super::internal)??;
                                    }
                                }
                                log_stderr(
                                    "info",
                                    "gateway",
                                    json!({"event":"gateway_envelope_refresh"}).to_string(),
                                );
                                drop(permit);
                                // Re-run authentication, admission, scope and
                                // routing against the refreshed view, not the
                                // old grant. Charge the client request once.
                                return Box::pin(self.forward_attempt(
                                    Request::from_parts(parts, Body::from(body)),
                                    true,
                                ))
                                .await;
                            }
                            if !stale {
                                self.check_epoch(tenant, &target, &headers)
                                    .map_err(|refusal| refusal.error(target.operation))?;
                            }
                            let mut response = Response::new(Body::from(bytes));
                            *response.status_mut() = StatusCode::UNAUTHORIZED;
                            *response.headers_mut() = headers;
                            if let Some(cookie) = refresh {
                                response.headers_mut().append(header::SET_COOKIE, cookie);
                            }
                            return Ok(response);
                        }
                        // A generic 401 is not a reader-fallback signal either.
                        break upstream;
                    }
                    if target.fallback.is_none()
                        || (eligible_reader(&upstream, &target)
                            && self
                                .check_epoch(tenant, &target, &response_headers(upstream.headers()))
                                .is_ok())
                    {
                        break upstream;
                    }
                    (
                        gateway::Delivery::ResponseLost,
                        ApiError::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "reader_ineligible",
                            "the reader is unavailable or has a different lineage, binding generation or epoch",
                        ),
                    )
                }
                Ok(Err(error)) => (
                    if error.is_connect() {
                        gateway::Delivery::NotSent
                    } else {
                        gateway::Delivery::Sent
                    },
                    upstream_failure(error.is_connect(), error.is_timeout(), target.operation),
                ),
                // Whether the request was sent before the head timeout is unknown.
                Err(_) => (
                    gateway::Delivery::Sent,
                    upstream_failure(false, true, target.operation),
                ),
            };
            if !strict_read
                && delivery.may_retry(target.operation)
                && let Some(writer) = target.fallback.take()
            {
                fallback = Some(failure.code);
                target.endpoint = writer;
            } else {
                return Err(failure);
            }
        };
        let status = upstream.status();
        let headers = response_headers(upstream.headers());
        if let Err(refusal) = self.check_epoch(tenant, &target, &headers) {
            log_stderr(
                "warn",
                "gateway",
                json!({"event":"gateway_upstream_failed","code":"backend_epoch_stale",
                    "operation":operation_name(target.operation)})
                .to_string(),
            );
            return Err(refusal.error(target.operation));
        }
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(4);
        let operation = target.operation;
        tokio::spawn(pump(
            upstream,
            sender,
            self.upstream_timeout,
            cancel,
            permit,
            operation,
        ));
        let mut response = Response::new(Body::from_stream(Relay::new(receiver)));
        *response.status_mut() = status;
        *response.headers_mut() = headers;
        // `response_headers` dropped any backend Set-Cookie; this is ours.
        if let Some(cookie) = refresh {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
        Ok(response)
    }
}

async fn dispatch<F: Future>(
    send: F,
    timeout: Duration,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
    operation: Operation,
) -> Result<Result<F::Output, tokio::time::error::Elapsed>, ApiError> {
    let started = AtomicBool::new(false);
    tokio::pin!(send);
    let send = std::future::poll_fn(|cx| {
        started.store(true, Ordering::Relaxed);
        send.as_mut().poll(cx)
    });
    tokio::select! {
        biased;
        // Nothing is retried after a cancel, not even a read.
        () = cancelled(cancel) => Err(drain_cancelled("dispatch", operation, started.load(Ordering::Relaxed))),
        sent = tokio::time::timeout(timeout, send) => Ok(sent),
    }
}

fn require_qualification_reader(target: &gateway::Target) -> Result<(), ApiError> {
    let refused = || {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "qualification_reader_required",
            "reader-only qualification requires an opted-in reader on a distinct valid origin",
        )
    };
    // Keep fallback as the reader marker: clearing it skips response eligibility.
    let writer = target.fallback.as_deref().ok_or_else(refused)?;
    let uri = axum::http::Uri::from_static("/");
    let reader = upstream_url(&target.endpoint, &uri)?;
    let writer = upstream_url(writer, &uri)?;
    if reader.origin() == writer.origin() {
        return Err(refused());
    }
    Ok(())
}

fn eligible_reader(upstream: &reqwest::Response, target: &gateway::Target) -> bool {
    let headers = upstream.headers();
    upstream.status() != StatusCode::SERVICE_UNAVAILABLE
        && headers
            .get("x-vlite-lineage")
            .is_some_and(|value| value.as_bytes() == format!("{:016x}", target.lineage).as_bytes())
        && headers
            .get("x-vlite-binding-generation")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            == Some(target.binding_generation)
}

/// Copies the upstream body to the client. Each wait for the next piece, and
/// each wait for the client to take one, gets `idle`, so a long stream is not
/// cut off while data keeps moving. A stall, an error, a client that stops
/// reading or a drain cancel ends the copy without `Piece::End`, which the
/// client sees as a truncated body. `_permit` is held until the copy ends.
async fn pump(
    mut upstream: reqwest::Response,
    sender: tokio::sync::mpsc::Sender<Piece>,
    idle: Duration,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    _permit: tokio::sync::OwnedSemaphorePermit,
    operation: Operation,
) {
    loop {
        let next = tokio::select! {
            biased;
            () = cancelled(&mut cancel) => {
                log_drain_cancelled("response_body", operation);
                return;
            }
            next = tokio::time::timeout(idle, upstream.chunk()) => next,
        };
        let piece = match next {
            Ok(Ok(Some(chunk))) => Piece::Data(chunk),
            Ok(Ok(None)) => Piece::End,
            Ok(Err(_)) | Err(_) => {
                log_stderr(
                    "warn",
                    "gateway",
                    json!({"event":"gateway_upstream_failed","code":"response_cut_short",
                        "operation":operation_name(operation)})
                    .to_string(),
                );
                return;
            }
        };
        let end = matches!(piece, Piece::End);
        let delivered = tokio::select! {
            biased;
            () = cancelled(&mut cancel) => {
                log_drain_cancelled("response_body", operation);
                return;
            }
            delivered = tokio::time::timeout(idle, sender.send(piece)) => delivered,
        };
        match delivered {
            Ok(Ok(())) if !end => {}
            Ok(_) => return,
            Err(_) => {
                log_stderr(
                    "warn",
                    "gateway",
                    json!({"event":"gateway_client_stalled","operation":operation_name(operation)})
                        .to_string(),
                );
                return;
            }
        }
    }
}

/// One piece of a relayed response body; only `End` finishes it cleanly.
enum Piece {
    Data(Bytes),
    End,
}

/// The client's view of a relayed body: if the pump stops without `End`,
/// the body ends with an error, so the response is never mistaken for a
/// complete one.
struct Relay {
    receiver: tokio::sync::mpsc::Receiver<Piece>,
    finished: bool,
}

impl Relay {
    fn new(receiver: tokio::sync::mpsc::Receiver<Piece>) -> Self {
        Self {
            receiver,
            finished: false,
        }
    }
}

impl tokio_stream::Stream for Relay {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        if self.finished {
            return Poll::Ready(None);
        }
        match self.receiver.poll_recv(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Piece::Data(bytes))) => Poll::Ready(Some(Ok(bytes))),
            Poll::Ready(Some(Piece::End)) => {
                self.finished = true;
                Poll::Ready(None)
            }
            Poll::Ready(None) => {
                self.finished = true;
                Poll::Ready(Some(Err(std::io::Error::other(
                    "backend response cut short",
                ))))
            }
        }
    }
}

fn too_large(limit: usize) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "payload_too_large",
        format!("the request body must be complete and at most {limit} bytes"),
    )
}

/// The request's `Content-Length`, when it is a number.
fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
}

fn body_timeout() -> ApiError {
    log_stderr(
        "warn",
        "gateway",
        json!({"event":"request_body_timeout"}).to_string(),
    );
    ApiError::new(
        StatusCode::REQUEST_TIMEOUT,
        "request_body_timeout",
        "the request body stalled; nothing was sent",
    )
}

/// Reads a request body of at most `limit` bytes, giving each wait for the
/// next piece `idle`, so a client that stops sending cannot hold its slot.
/// A client that keeps sending slowly can, for up to `limit` waits; a
/// caller that must bound the whole read wraps it in its own deadline.
async fn receive_body(body: Body, limit: usize, idle: Duration) -> Result<Bytes, ApiError> {
    use tokio_stream::StreamExt;
    let mut stream = body.into_data_stream();
    let mut received = Vec::new();
    loop {
        match tokio::time::timeout(idle, stream.next()).await {
            Ok(None) => return Ok(Bytes::from(received)),
            Ok(Some(Ok(piece))) => {
                if piece.len() > limit - received.len() {
                    return Err(too_large(limit));
                }
                received.extend_from_slice(&piece);
            }
            Ok(Some(Err(_))) => return Err(too_large(limit)),
            Err(_) => return Err(body_timeout()),
        }
    }
}

fn log_drain_cancelled(phase: &str, operation: Operation) {
    log_stderr(
        "warn",
        "gateway",
        json!({"event":"drain_cancelled","phase":phase,"operation":operation_name(operation)})
            .to_string(),
    );
}

/// The client error for a request cancelled at the drain deadline: a write
/// that may have been sent is ambiguous, anything else was not completed.
fn drain_cancelled(phase: &str, operation: Operation, sent: bool) -> ApiError {
    log_drain_cancelled(phase, operation);
    if sent && matches!(operation, Operation::Write) {
        gateway::ambiguous_write()
    } else {
        gateway_trust::draining()
    }
}

fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::Read => "read",
        Operation::Write => "write",
    }
}

/// The client error for a failed forward. Only a connect failure proves
/// nothing was sent; otherwise a write may have been applied.
fn upstream_failure(connect: bool, timed_out: bool, operation: Operation) -> ApiError {
    let failure = if connect {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "backend_unavailable",
            "the tenant's backend could not be reached; nothing was sent",
        )
    } else if matches!(operation, Operation::Write) {
        gateway::ambiguous_write()
    } else if timed_out {
        ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "backend_timeout",
            "the tenant's backend did not answer in time",
        )
    } else {
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "backend_failed",
            "the tenant's backend connection failed",
        )
    };
    log_stderr(
        "warn",
        "gateway",
        json!({"event":"gateway_upstream_failed","code":failure.code,
            "operation":operation_name(operation)})
        .to_string(),
    );
    failure
}

/// The single bearer credential, if it is a tenant `vlk_` credential.
fn tenant_bearer(headers: &HeaderMap) -> Option<&str> {
    super::bearer(headers).filter(|token| token.starts_with("vlk_"))
}

/// Absolute, with no `.`/`..` segment, backslash or percent-encoded dot,
/// slash or backslash: nothing a backend or URL parser could resolve to a
/// different path than the one classified.
fn safe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.starts_with('/')
        && !path.contains('\\')
        && !["%2e", "%2f", "%5c"]
            .iter()
            .any(|encoded| lower.contains(encoded))
        && path
            .split('/')
            .all(|segment| !matches!(segment, "." | ".."))
}

/// The record's origin with the caller's path and query, refusing a record
/// endpoint that carries credentials, a path, query or fragment, and any
/// result whose path or query differs from the caller's.
fn upstream_url(endpoint: &str, uri: &axum::http::Uri) -> Result<reqwest::Url, ApiError> {
    let misrouted = || {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "tenant_route_invalid",
            "the tenant's directory record has an unusable writer endpoint",
        )
    };
    let base = reqwest::Url::parse(endpoint).map_err(|_| misrouted())?;
    if !matches!(base.scheme(), "http" | "https")
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || !matches!(base.path(), "" | "/")
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(misrouted());
    }
    let tail = uri.path_and_query().map_or("/", |tail| tail.as_str());
    let url = reqwest::Url::parse(&format!("{}{tail}", base.origin().ascii_serialization()))
        .map_err(|_| misrouted())?;
    if url.path() != uri.path() || url.query() != uri.query() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "the path or query does not survive URL normalization unchanged",
        ));
    }
    Ok(url)
}

/// Headers that are never forwarded either way: hop-by-hop (RFC 9110
/// section 7.6.1) and proxy headers.
fn hop_by_hop(name: &str) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
    ) || name.starts_with("proxy-")
}

/// Header names a `Connection` header nominates as hop-by-hop.
fn nominated(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The caller's headers that may reach a backend: no credential, cookie,
/// principal, epoch, forwarding/proxy, host, framing or hop-by-hop header.
fn request_headers(incoming: &HeaderMap) -> HeaderMap {
    let nominated = nominated(incoming);
    let mut headers = HeaderMap::new();
    for (name, value) in incoming {
        let name_text = name.as_str();
        let dropped = hop_by_hop(name_text)
            || matches!(
                name_text,
                "authorization"
                    | "cookie"
                    | "forwarded"
                    | "x-real-ip"
                    | "host"
                    | "expect"
                    | "content-length"
                    | "x-vlite-epoch"
            )
            || name_text == principal_envelope::HEADER
            || name_text.starts_with("x-forwarded-")
            || nominated.iter().any(|nominated| nominated == name_text);
        if !dropped {
            headers.append(name.clone(), value.clone());
        }
    }
    headers
}

/// The backend's response headers without hop-by-hop or `Set-Cookie`.
fn response_headers(incoming: &HeaderMap) -> HeaderMap {
    let nominated = nominated(incoming);
    let mut headers = HeaderMap::new();
    for (name, value) in incoming {
        let name_text = name.as_str();
        if !(hop_by_hop(name_text)
            || name_text == "set-cookie"
            || nominated.iter().any(|nominated| nominated == name_text))
        {
            headers.append(name.clone(), value.clone());
        }
    }
    headers
}

/// Per-credential edge buckets: capacity and refill rate are both this
/// replica's share. The backend's own bucket and quotas still apply.
struct Buckets {
    max: usize,
    entries: Mutex<HashMap<String, Bucket>>,
}

#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    share: f64,
    at: Instant,
}

impl Bucket {
    fn refill(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.tokens = elapsed.mul_add(self.share, self.tokens).min(self.share);
        self.at = now;
    }
}

impl Buckets {
    fn new(max: usize) -> Self {
        Self {
            max,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Takes one request from credential `id`'s bucket. At `max` buckets,
    /// full ones (indistinguishable from new) are evicted; if none is full,
    /// the request is refused rather than the bound exceeded.
    fn take(&self, id: &str, share: f64, now: Instant) -> Result<(), ApiError> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if !entries.contains_key(id) && entries.len() >= self.max {
            entries.retain(|_, bucket| {
                bucket.refill(now);
                bucket.tokens < bucket.share
            });
            if entries.len() >= self.max {
                return Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "rate_limit_capacity",
                    "too many rate-limited credentials are active on this gateway; retry later",
                ));
            }
        }
        let bucket = entries.entry(id.to_owned()).or_insert(Bucket {
            tokens: share,
            share,
            at: now,
        });
        // A changed limit applies from the next snapshot on.
        bucket.share = share;
        bucket.refill(now);
        if bucket.tokens < 1.0 {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "credential request rate exceeded",
            ));
        }
        bucket.tokens -= 1.0;
        Ok(())
    }
}

/// Command-line flags: each allowed flag at most once with one value.
/// Errors never echo an argument (a mistyped value may be a secret).
pub(super) fn flags(
    args: &[OsString],
    allowed: &[&'static str],
    usage: &str,
) -> Result<BTreeMap<&'static str, OsString>, String> {
    let mut values = BTreeMap::new();
    let mut rest = args.iter().enumerate();
    while let Some((position, flag)) = rest.next() {
        let name = flag
            .to_str()
            .and_then(|flag| allowed.iter().copied().find(|allowed| *allowed == flag))
            .ok_or_else(|| {
                format!(
                    "invalid_arguments: argument {} is not an option of this command; usage: {usage}",
                    position + 1
                )
            })?;
        let (_, value) = rest
            .next()
            .ok_or_else(|| format!("invalid_arguments: {name} needs a value; usage: {usage}"))?;
        if values.insert(name, value.clone()).is_some() {
            return Err(format!(
                "invalid_arguments: {name} is given more than once; usage: {usage}"
            ));
        }
    }
    Ok(values)
}

pub(super) fn utf8(name: &str, value: OsString) -> Result<String, String> {
    value
        .into_string()
        .map_err(|_| format!("invalid_arguments: {name} must be valid UTF-8"))
}

/// Writes a new file (never replacing one); owner-only on Unix.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `vlite-server gateway-keygen`: a new Ed25519 signing seed file and its
/// public bundle. Neither key is printed; existing files are never replaced.
pub fn gateway_keygen(args: &[OsString]) -> Result<Value, String> {
    let mut values = flags(
        args,
        &[
            "--kid",
            "--generation",
            "--signing-key-out",
            "--public-bundle-out",
        ],
        KEYGEN_USAGE,
    )?;
    let mut take = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| format!("invalid_arguments: {name} is required; usage: {KEYGEN_USAGE}"))
    };
    let kid = utf8("--kid", take("--kid")?)?;
    let generation = utf8("--generation", take("--generation")?)?
        .parse::<u64>()
        .map_err(|_| "invalid_arguments: --generation must be a positive integer".to_owned())?;
    let key_out = PathBuf::from(take("--signing-key-out")?);
    let bundle_out = PathBuf::from(take("--public-bundle-out")?);
    if key_out == bundle_out {
        return Err("invalid_arguments: the two output files must differ".to_owned());
    }
    for (what, path) in [("signing key", &key_out), ("public bundle", &bundle_out)] {
        if std::fs::symlink_metadata(path).is_ok() {
            return Err(format!(
                "output_exists: the {what} output already exists; nothing was written"
            ));
        }
    }
    let (mut seed, bundle) = principal_envelope::generate(&kid, generation)
        .map_err(|error| format!("invalid_arguments: {error}"))?;
    seed.push('\n');
    let written = write_new(&key_out, seed.as_bytes());
    // Best-effort scrub of the encoded seed's buffer.
    seed.into_bytes().fill(0);
    written.map_err(|error| format!("write_failed: signing key output: {}", error.kind()))?;
    let bundle = serde_json::to_vec_pretty(&bundle).map_err(|error| error.to_string())?;
    if let Err(error) = write_new(&bundle_out, &bundle) {
        let _ = std::fs::remove_file(&key_out);
        return Err(format!(
            "write_failed: public bundle output: {}",
            error.kind()
        ));
    }
    Ok(json!({"kid":kid,"generation":generation,
        "signing_key_file":key_out.display().to_string(),
        "public_bundle_file":bundle_out.display().to_string()}))
}

enum Mutation {
    Revoke(String),
    Suspend(String, bool),
    Reimport(u64),
}

/// Name of the admin-directory file `control-state` locks, so two commands
/// on one admin directory never interleave.
pub(super) const CONTROL_STATE_LOCK: &str = "control-state.lock";

#[derive(Debug)]
pub(super) struct ControlStateLock {
    pub(super) file: std::fs::File,
}

impl ControlStateLock {
    pub(super) fn acquire(file: std::fs::File) -> Result<Self, std::fs::TryLockError> {
        file.try_lock()?;
        Ok(Self { file })
    }
}

impl Drop for ControlStateLock {
    fn drop(&mut self) {
        // Closing our descriptor alone can leave the lock held across a concurrent fork.
        let _ = self.file.unlock();
    }
}

/// `vlite-server control-state publish|update`: the shared control state's
/// command line, through its compare-and-swap. `publish` creates generation 1
/// from the admin directory's credentials and tenants (plus an optional
/// tenant directory) and refuses an existing object. `update` publishes the
/// next generation with exactly one change:
/// - `--revoke-credential`, `--suspend-tenant` or `--resume-tenant` applies
///   the change to the admin directory (for its audit log) and then to the
///   published state, never republishing the rest of the admin directory, so
///   concurrent or stale admin directories cannot undo each other's changes
///   (security review, finding 1). The local change is applied first, so a
///   failed publish leaves it applied and unpublished; repeating the command
///   is safe (the change is idempotent) and publishes it.
/// - `--reimport-if-generation <n>` republishes the admin directory's
///   credentials and tenants (to publish newly issued credentials or new
///   tenants), only while the published generation is still `n`; restrictions
///   already published stay.
/// - `--directory-file` alone replaces only the tenant routes; with one of the
///   above it replaces them too.
///
/// One command at a time runs per admin directory (`control-state.lock`,
/// else `admin_dir_busy`). The store is blocking: call off the async runtime.
pub fn control_state_command(args: &[OsString]) -> Result<Value, String> {
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {CONTROL_USAGE}");
    let (verb, rest) = args
        .split_first()
        .ok_or_else(|| usage("a verb is required"))?;
    let publish = match verb.to_str() {
        Some("publish") => true,
        Some("update") => false,
        _ => return Err(usage("the verb must be publish or update")),
    };
    let mut allowed = vec![
        "--target-file",
        "--object",
        "--shared-key-file",
        "--admin-dir",
        "--directory-file",
    ];
    if !publish {
        allowed.extend([
            "--revoke-credential",
            "--suspend-tenant",
            "--resume-tenant",
            "--reimport-if-generation",
        ]);
    }
    let mut values = flags(rest, &allowed, CONTROL_USAGE)?;
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(&format!("{name} is required")))
    };
    let source = Source {
        target_file: PathBuf::from(required("--target-file")?),
        object: utf8("--object", required("--object")?)?,
        shared_key_file: None,
    };
    let admin_dir = PathBuf::from(required("--admin-dir")?);
    let source = Source {
        shared_key_file: values.remove("--shared-key-file").map(PathBuf::from),
        ..source
    };
    source
        .validate()
        .map_err(|error| format!("invalid_arguments: {error}"))?;
    let mut mutations = Vec::new();
    for (flag, make) in [
        (
            "--revoke-credential",
            (|id| Mutation::Revoke(id)) as fn(String) -> Mutation,
        ),
        ("--suspend-tenant", |id| Mutation::Suspend(id, true)),
        ("--resume-tenant", |id| Mutation::Suspend(id, false)),
    ] {
        if let Some(value) = values.remove(flag) {
            mutations.push(make(utf8(flag, value)?));
        }
    }
    if let Some(value) = values.remove("--reimport-if-generation") {
        let generation = utf8("--reimport-if-generation", value)?
            .parse::<u64>()
            .ok()
            .filter(|generation| *generation > 0)
            .ok_or_else(|| {
                usage("--reimport-if-generation must be a published generation (1 or more)")
            })?;
        mutations.push(Mutation::Reimport(generation));
    }
    if mutations.len() > 1 {
        return Err(usage(
            "give at most one of --revoke-credential, --suspend-tenant, --resume-tenant, --reimport-if-generation",
        ));
    }
    let api = |error: ApiError| format!("{}: {}", error.code, error.message);
    let directory = values
        .remove("--directory-file")
        .map(|path| control_state::read_directory_file(Path::new(&path)))
        .transpose()
        .map_err(api)?;
    if !publish && mutations.is_empty() && directory.is_none() {
        return Err(usage(
            "update needs one of --revoke-credential, --suspend-tenant, --resume-tenant, --reimport-if-generation or --directory-file",
        ));
    }
    let directory_admin = std::fs::canonicalize(&admin_dir)
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| usage("--admin-dir must be an existing admin directory"))?;
    let io = |what: &str| {
        let what = what.to_owned();
        move |error: std::io::Error| format!("admin_dir_invalid: {what}: {}", error.kind())
    };
    // Held until the command returns; the OS releases it if the process dies.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory_admin.join(CONTROL_STATE_LOCK))
        .map_err(io("control-state lock"))?;
    let lock = ControlStateLock::acquire(lock).map_err(|_| {
        "admin_dir_busy: another control-state command is running on this admin directory"
            .to_owned()
    })?;
    let log = audit::Log::open(&directory_admin).map_err(io("audit log"))?;
    let credentials = credentials::Store::load(&directory_admin).map_err(io("credentials"))?;
    let tenants = tenants::Store::load(&directory_admin).map_err(io("tenants"))?;
    let objects = source
        .connect()
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    let now = admin::now_ms() as u64;
    let snapshot = if publish {
        let snapshot = Snapshot::import(&credentials, Some(&tenants)).map_err(api)?;
        let snapshot = snapshot.with_directory(directory.unwrap_or_default());
        objects.create(snapshot, now).map_err(api)?
    } else {
        let (edit, expected) = match mutations.pop() {
            Some(Mutation::Revoke(id)) => {
                credentials
                    .revoke_id(&log, &id, now, Some("control-state-cli"))
                    .map_err(api)?;
                (control_state::Edit::Revoke(id), None)
            }
            Some(Mutation::Suspend(id, suspend)) => {
                tenants
                    .set_suspended(&log, &id, suspend, now, "control-state-cli")
                    .map_err(api)?;
                (control_state::Edit::Suspend(id, suspend), None)
            }
            Some(Mutation::Reimport(generation)) => (
                control_state::Edit::Reimport(&credentials, &tenants),
                Some(generation),
            ),
            None => (control_state::Edit::Directory, None),
        };
        objects
            .apply(now, &edit, directory.as_deref(), expected)
            .map_err(api)?
    };
    drop(lock);
    Ok(json!({"generation":snapshot.generation(),"object":source.object}))
}

#[cfg(test)]
#[path = "gateway_dashboard_tests.rs"]
mod dashboard_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const TENANT: &str = "0123456789abcdef0123456789abcdef";

    pub(super) struct Upstream {
        pub(super) endpoint: String,
        pub(super) requests: Arc<Mutex<Vec<(HeaderMap, Bytes)>>>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for Upstream {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    pub(super) async fn upstream(
        status: StatusCode,
        headers: HeaderMap,
        delay: Duration,
    ) -> Upstream {
        upstream_after(status, headers, move || tokio::time::sleep(delay)).await
    }

    async fn upstream_after<F: Future + Send>(
        status: StatusCode,
        headers: HeaderMap,
        before_reply: impl Fn() -> F + Clone + Send + Sync + 'static,
    ) -> Upstream {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let router = Router::new().fallback(move |request: Request| {
            let captured = captured.clone();
            let headers = headers.clone();
            let before_reply = before_reply.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = axum::body::to_bytes(body, 1024).await.unwrap();
                captured.lock().unwrap().push((parts.headers, body));
                before_reply().await;
                (status, headers, "backend answer")
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Upstream {
            endpoint,
            requests,
            task,
        }
    }

    fn reader_headers() -> HeaderMap {
        map(&[
            ("x-vlite-epoch", "5"),
            ("x-vlite-lineage", "0000000000001234"),
            ("x-vlite-binding-generation", "3"),
            ("x-vlite-applied-age-ms", "12"),
            ("x-vlite-applied-sequence", "42"),
        ])
    }

    fn routed_gateway(
        writer: &str,
        reader: &str,
        routing: control_state::ReadRouting,
    ) -> (Arc<Gateway>, String) {
        let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
        record.writer = writer.to_owned();
        record.reader = Some(reader.to_owned());
        record.read_routing = routing;
        let (gateway, token, _) = gateway_with_route(record);
        (gateway, token)
    }

    fn gateway_with_route(
        record: control_state::Route,
    ) -> (Arc<Gateway>, String, control_state::Objects) {
        gateway_with_dashboard(record, None)
    }

    pub(super) fn gateway_with_dashboard(
        record: control_state::Route,
        dashboard: Option<GatewaySessions>,
    ) -> (Arc<Gateway>, String, control_state::Objects) {
        let (credentials, tokens) =
            credentials::tests::issued(&[("aaaaaaaaaaaa", Some(TENANT))], 0x1234);
        let tenants = tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)]);
        let snapshot = Snapshot::import(&credentials, Some(&tenants))
            .unwrap()
            .with_directory(vec![record]);
        let mut value = serde_json::to_value(snapshot).unwrap();
        value["credentials"][0]["operations"] = json!(["read", "write", "search", "collections"]);
        let snapshot = serde_json::from_value(value).unwrap();
        let store = Arc::new(super::super::cloud_backup::fake::Memory::default());
        let objects = control_state::Objects::new(store.clone(), "control/state.json");
        objects.create(snapshot, admin::now_ms() as u64).unwrap();
        let feed = Arc::new(
            Feed::new(
                control_state::Objects::new(store, "control/state.json"),
                60_000,
                1_000,
            )
            .unwrap(),
        );
        feed.poll_once().unwrap();
        (gateway_on(feed, dashboard), tokens[0].clone(), objects)
    }

    /// Another gateway replica on the same control state: nothing else is
    /// shared, its dashboard sessions included.
    pub(super) fn gateway_on(feed: Arc<Feed>, dashboard: Option<GatewaySessions>) -> Arc<Gateway> {
        Arc::new(Gateway {
            feed,
            signer: Signer::from_seed("gw-1", &[7; 32]).unwrap(),
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
            upstream_timeout: Duration::from_millis(100),
            draining: AtomicBool::new(false),
            cancel: tokio::sync::watch::Sender::new(false),
            in_flight: Arc::new(Semaphore::new(8)),
            login_slots: Arc::new(Semaphore::new(LOGIN_SLOTS)),
            buckets: Buckets::new(8),
            max_request_bytes: 1024,
            envelope_lifetime_ms: 5_000,
            max_replicas: 1,
            read_policy: ReadPolicy::Normal,
            dashboard,
            secret_projection: None,
        })
    }

    fn qualification(mut gateway: Arc<Gateway>) -> Arc<Gateway> {
        let gateway_mut = Arc::get_mut(&mut gateway).unwrap();
        gateway_mut.read_policy = ReadPolicy::ReaderOnlyQualification;
        gateway_mut.upstream_timeout = Duration::from_secs(10);
        gateway
    }

    #[test]
    fn read_policy_config_is_explicit_and_rejects_null_or_malformed_values() {
        let mut config = json!({
            "bind":"127.0.0.1:8080",
            "control_state":{"target_file":"unused.json","object":"control/state.json"},
            "s_ctl_ms":30000, "poll_interval_ms":1000, "max_replicas":1,
            "envelope_lifetime_ms":5000, "public_key_bundle_file":"public.json",
            "signing_key_file":"signing.json", "active_kid":"gw-1",
            "readiness_propagation_ms":0, "drain_timeout_ms":5000,
            "max_request_bytes":1024, "max_in_flight":8,
            "upstream_timeout_ms":1000, "max_buckets":8
        });
        assert_eq!(
            serde_json::from_value::<GatewayFile>(config.clone())
                .unwrap()
                .read_policy,
            ReadPolicy::Normal
        );
        for (value, expected) in [
            ("normal", ReadPolicy::Normal),
            (
                "reader_only_qualification",
                ReadPolicy::ReaderOnlyQualification,
            ),
        ] {
            config["read_policy"] = json!(value);
            assert_eq!(
                serde_json::from_value::<GatewayFile>(config.clone())
                    .unwrap()
                    .read_policy,
                expected
            );
        }
        for value in [
            Value::Null,
            json!("reader_only"),
            json!(""),
            json!(true),
            json!(1),
            json!([]),
            json!({}),
            json!({"normal":null}),
            json!({"reader_only_qualification":null}),
        ] {
            config["read_policy"] = value;
            assert!(serde_json::from_value::<GatewayFile>(config.clone()).is_err());
        }
    }

    #[tokio::test]
    async fn qualification_reader_failures_never_dispatch_to_writer() {
        let mut invalid_headers = Vec::new();
        for name in [
            "x-vlite-lineage",
            "x-vlite-binding-generation",
            "x-vlite-epoch",
        ] {
            for value in [None, Some("invalid"), Some("0")] {
                let mut headers = reader_headers();
                headers.remove(name);
                if let Some(value) = value {
                    headers.insert(name, value.parse().unwrap());
                }
                invalid_headers.push(headers);
            }
        }
        for (status, headers, delay) in std::iter::once((
            StatusCode::SERVICE_UNAVAILABLE,
            reader_headers(),
            Duration::ZERO,
        ))
        .chain(
            invalid_headers
                .into_iter()
                .map(|headers| (StatusCode::OK, headers, Duration::ZERO)),
        )
        .chain(std::iter::once((
            StatusCode::OK,
            reader_headers(),
            Duration::from_secs(1),
        ))) {
            let writer = upstream(
                StatusCode::OK,
                map(&[("x-vlite-epoch", "5")]),
                Duration::ZERO,
            )
            .await;
            let reader = upstream(status, headers, delay).await;
            let (gateway, token) = routed_gateway(
                &writer.endpoint,
                &reader.endpoint,
                control_state::ReadRouting::Readers,
            );
            let mut gateway = qualification(gateway);
            if !delay.is_zero() {
                Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_millis(100);
            }
            let response = routed_request(gateway, &token, false).await;
            assert_eq!(
                response.status(),
                if delay.is_zero() {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::GATEWAY_TIMEOUT
                }
            );
            assert_eq!(reader.requests.lock().unwrap().len(), 1);
            assert_eq!(writer.requests.lock().unwrap().len(), 0);
        }
    }

    #[tokio::test]
    async fn qualification_connection_refusal_never_dispatches_to_writer() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let reader = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader,
            control_state::ReadRouting::Readers,
        );
        let response = routed_request(qualification(gateway), &token, false).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(writer.requests.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn qualification_requires_an_opted_in_valid_distinct_reader() {
        for case in [
            "missing",
            "writer_only",
            "same_origin",
            "invalid_reader",
            "invalid_writer",
        ] {
            let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
            record.writer = writer.endpoint.clone();
            record.reader = Some(reader.endpoint.clone());
            record.read_routing = control_state::ReadRouting::Readers;
            match case {
                "missing" => {
                    record.reader = None;
                    record.read_routing = control_state::ReadRouting::WriterOnly;
                }
                "writer_only" => record.read_routing = control_state::ReadRouting::WriterOnly,
                "same_origin" => record.reader = Some(format!("{}/", writer.endpoint)),
                "invalid_reader" => record.reader = Some(format!("{}/prefix", reader.endpoint)),
                "invalid_writer" => record.writer = "not a url".into(),
                _ => unreachable!(),
            }
            let (gateway, token, _) = gateway_with_route(record);
            let gateway = qualification(gateway);
            let response = routed_request(gateway.clone(), &token, false).await;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{case}");
            assert_eq!(writer.requests.lock().unwrap().len(), 0, "{case}");
            assert_eq!(reader.requests.lock().unwrap().len(), 0, "{case}");
            if case != "invalid_writer" {
                let response = routed_request(gateway, &token, true).await;
                assert_eq!(response.status(), StatusCode::OK, "{case}");
                assert_eq!(writer.requests.lock().unwrap().len(), 1, "{case}");
                assert_eq!(reader.requests.lock().unwrap().len(), 0, "{case}");
            }
        }
    }

    #[tokio::test]
    async fn qualification_local_routes_and_unauthenticated_reads_are_unchanged() {
        let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let (gateway, _) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::WriterOnly,
        );
        let gateway = qualification(gateway);
        for (path, expected) in [
            ("/health", StatusCode::OK),
            ("/ready", StatusCode::OK),
            ("/v1/collections", StatusCode::UNAUTHORIZED),
        ] {
            let response = gateway
                .clone()
                .forward(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap_or_else(IntoResponse::into_response);
            assert_eq!(response.status(), expected);
        }
        assert_eq!(writer.requests.lock().unwrap().len(), 0);
        assert_eq!(reader.requests.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn qualification_reader_still_requires_fresh_control_state() {
        let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::from_millis(500)).await;
        let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
        record.writer = writer.endpoint.clone();
        record.reader = Some(reader.endpoint.clone());
        record.read_routing = control_state::ReadRouting::Readers;
        let (gateway, token, objects) = gateway_with_route(record);
        let mut gateway = qualification(gateway);
        let settings = Arc::get_mut(&mut gateway).unwrap();
        settings.feed = Arc::new(Feed::new(objects, 250, 10).unwrap());
        settings.feed.poll_once().unwrap();
        let response = routed_request(gateway.clone(), &token, false).await;
        assert!(gateway.feed.current().is_err());
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(writer.requests.lock().unwrap().len(), 0);
        assert_eq!(reader.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn qualification_healthy_post_reads_and_writes_keep_their_targets() {
        let writer = upstream(
            StatusCode::CREATED,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(StatusCode::ACCEPTED, reader_headers(), Duration::ZERO).await;
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        let gateway = qualification(gateway);
        let response = routed_request(gateway.clone(), &token, false).await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            "backend answer"
        );
        assert_eq!(writer.requests.lock().unwrap().len(), 0);
        assert_eq!(reader.requests.lock().unwrap().len(), 1);
        let response = routed_request(gateway, &token, true).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
        assert_eq!(reader.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn qualification_stale_refresh_reauthorizes_and_rechecks_reader_policy() {
        for case in [
            "unchanged",
            "revoked",
            "missing",
            "writer_only",
            "same_origin",
            "failed_reader",
        ] {
            let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let reader = stale_backend(false, false).await;
            let failed_reader = upstream(
                StatusCode::SERVICE_UNAVAILABLE,
                reader_headers(),
                Duration::ZERO,
            )
            .await;
            let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
            record.writer = writer.endpoint.clone();
            record.reader = Some(reader.endpoint.clone());
            record.read_routing = control_state::ReadRouting::Readers;
            record.audience = "backend-a".into();
            let (gateway, token, objects) = gateway_with_route(record.clone());
            let gateway = qualification(gateway);
            if case == "revoked" {
                objects
                    .apply(
                        admin::now_ms() as u64,
                        &control_state::Edit::Revoke("aaaaaaaaaaaa".into()),
                        None,
                        None,
                    )
                    .unwrap();
            } else {
                match case {
                    "missing" => {
                        record.reader = None;
                        record.read_routing = control_state::ReadRouting::WriterOnly;
                    }
                    "writer_only" => record.read_routing = control_state::ReadRouting::WriterOnly,
                    "same_origin" => record.reader = Some(format!("{}/", writer.endpoint)),
                    "failed_reader" => record.reader = Some(failed_reader.endpoint.clone()),
                    _ => {}
                }
                objects
                    .update(admin::now_ms() as u64, |snapshot| {
                        Ok(snapshot.clone().with_directory(vec![record.clone()]))
                    })
                    .unwrap();
            }
            let response = routed_request(gateway.clone(), &token, false).await;
            let expected = match case {
                "unchanged" => StatusCode::CREATED,
                "revoked" => StatusCode::UNAUTHORIZED,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            assert_eq!(response.status(), expected, "{case}");
            assert_eq!(gateway.feed.current().unwrap().generation(), 2);
            assert_eq!(writer.requests.lock().unwrap().len(), 0, "{case}");
            let requests = reader.requests.lock().unwrap();
            assert_eq!(
                requests.len(),
                if case == "unchanged" { 2 } else { 1 },
                "{case}"
            );
            if case == "unchanged" {
                assert_eq!(requests[0].1, requests[1].1);
                assert_ne!(
                    requests[0].0[principal_envelope::HEADER],
                    requests[1].0[principal_envelope::HEADER]
                );
            }
            assert_eq!(
                failed_reader.requests.lock().unwrap().len(),
                usize::from(case == "failed_reader")
            );
        }
    }

    #[tokio::test]
    async fn qualification_second_stale_and_generic_401_never_fall_back() {
        for generic in [false, true] {
            let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let reader = stale_backend(true, generic).await;
            let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
            record.writer = writer.endpoint.clone();
            record.reader = Some(reader.endpoint.clone());
            record.read_routing = control_state::ReadRouting::Readers;
            record.audience = "backend-a".into();
            let (gateway, token, objects) = gateway_with_route(record);
            let gateway = qualification(gateway);
            objects
                .update(admin::now_ms() as u64, |snapshot| Ok(snapshot.clone()))
                .unwrap();
            let response = routed_request(gateway.clone(), &token, false).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(
                error_code(response).await,
                if generic {
                    "unauthorized"
                } else {
                    "envelope_stale"
                }
            );
            assert_eq!(
                reader.requests.lock().unwrap().len(),
                if generic { 1 } else { 2 }
            );
            assert_eq!(writer.requests.lock().unwrap().len(), 0);
            assert_eq!(
                gateway.feed.current().unwrap().generation(),
                if generic { 1 } else { 2 }
            );
        }
    }

    #[tokio::test]
    async fn read_policy_cannot_be_overridden_by_request_headers_or_query() {
        for strict in [false, true] {
            let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let reader = upstream(
                StatusCode::SERVICE_UNAVAILABLE,
                reader_headers(),
                Duration::ZERO,
            )
            .await;
            let (mut gateway, token) = routed_gateway(
                &writer.endpoint,
                &reader.endpoint,
                control_state::ReadRouting::Readers,
            );
            Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
            if strict {
                gateway = qualification(gateway);
            }
            let override_policy = if strict {
                "normal"
            } else {
                "reader_only_qualification"
            };
            let response = gateway
                .forward(
                    Request::builder()
                        .method(Method::GET)
                        .uri(format!("/v1/collections?read_policy={override_policy}"))
                        .header(header::AUTHORIZATION, format!("Bearer {token}"))
                        .header("x-vlite-read-policy", override_policy)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap_or_else(IntoResponse::into_response);
            assert_eq!(
                response.status(),
                if strict {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::OK
                }
            );
            assert_eq!(reader.requests.lock().unwrap().len(), 1);
            assert_eq!(writer.requests.lock().unwrap().len(), usize::from(!strict));
        }
    }

    #[tokio::test]
    async fn public_gateway_ready_never_reports_a_secret_projection_witness() {
        let ready = |gateway: Arc<Gateway>| async move {
            let response = gateway
                .forward(
                    Request::builder()
                        .uri("/ready")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap_or_else(IntoResponse::into_response);
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        };
        let (unbound, _, _) =
            gateway_with_route(control_state::Route::dedicated_for_test(TENANT, 5));
        let (status, body) = ready(unbound.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.get("secret_projection").is_none(), "{body}");

        let dir = tempfile::tempdir().unwrap();
        let projection = super::super::secret_projection::SecretProjection::for_test(
            "test-ha",
            "test-gateway",
            "gateway",
            "7",
            dir.path(),
        )
        .unwrap();
        let bound = gateway_on(unbound.feed.clone(), None);
        let mut bound = Arc::into_inner(bound).unwrap();
        bound.secret_projection = Some(projection);
        let bound = Arc::new(bound);
        let (status, body) = ready(bound.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.get("secret_projection").is_none(), "{body}");
    }

    async fn routed_request(gateway: Arc<Gateway>, token: &str, write: bool) -> Response {
        request_with_body(gateway, token, write, Body::from(r#"{"limit":3}"#)).await
    }

    async fn stale_backend(always_stale: bool, generic_401: bool) -> Upstream {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let signer = Signer::from_seed("gw-1", &[7; 32]).unwrap();
        let verifier = Arc::new(
            principal_envelope::Verifier::new(
                vec![("gw-1".into(), signer.public_key())],
                principal_envelope::Policy {
                    minimum_generation: 2,
                    ..principal_envelope::tests::policy(Some(TENANT))
                },
            )
            .unwrap(),
        );
        let router = Router::new().fallback(move |request: Request| {
            let captured = captured.clone();
            let verifier = verifier.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = axum::body::to_bytes(body, 1024).await.unwrap();
                let token = parts.headers[principal_envelope::HEADER].to_str().unwrap();
                let verified = verifier.verify(token, admin::now_ms() as u64);
                captured.lock().unwrap().push((parts.headers, body));
                let mut response = if generic_401 {
                    ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", "denied")
                        .into_response()
                } else if always_stale {
                    principal_envelope::Refusal::Stale.error().into_response()
                } else {
                    match verified {
                        Err(refusal) => refusal.error().into_response(),
                        Ok(_) => (StatusCode::CREATED, "executed once").into_response(),
                    }
                };
                response.headers_mut().extend(reader_headers());
                response
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Upstream {
            endpoint,
            requests,
            task,
        }
    }

    fn skewed_gateway(backend: &Upstream) -> (Arc<Gateway>, String, control_state::Objects) {
        let mut record = control_state::Route::shared_for_test(TENANT);
        record.writer = backend.endpoint.clone();
        record.audience = "backend-a".into();
        let (mut gateway, token, objects) = gateway_with_route(record);
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
        objects
            .update(admin::now_ms() as u64, |snapshot| Ok(snapshot.clone()))
            .unwrap();
        (gateway, token, objects)
    }

    #[tokio::test]
    async fn stale_envelope_refreshes_and_remints_once_with_the_same_write_body() {
        let backend = stale_backend(false, false).await;
        let (gateway, token, _) = skewed_gateway(&backend);
        let response = routed_request(gateway.clone(), &token, true).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(gateway.feed.current().unwrap().generation(), 2);
        let requests = backend.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].1, requests[1].1);
        assert_eq!(requests[1].1, r#"{"limit":3}"#);
        assert_ne!(
            requests[0].0[principal_envelope::HEADER],
            requests[1].0[principal_envelope::HEADER]
        );
    }

    #[tokio::test]
    async fn second_stale_envelope_is_surfaced_without_a_retry_loop() {
        let backend = stale_backend(true, false).await;
        let (gateway, token, _) = skewed_gateway(&backend);
        let response = routed_request(gateway, &token, true).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(response).await, "envelope_stale");
        assert_eq!(backend.requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn generic_401_is_not_retried_or_refreshed() {
        let backend = stale_backend(false, true).await;
        let (gateway, token, _) = skewed_gateway(&backend);
        let response = routed_request(gateway.clone(), &token, true).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(error_code(response).await, "unauthorized");
        assert_eq!(backend.requests.lock().unwrap().len(), 1);
        assert_eq!(gateway.feed.current().unwrap().generation(), 1);
    }

    #[tokio::test]
    async fn stale_envelope_refresh_refuses_a_revoked_principal_before_resend() {
        let backend = stale_backend(false, false).await;
        let (gateway, token, objects) = skewed_gateway(&backend);
        objects
            .apply(
                admin::now_ms() as u64,
                &control_state::Edit::Revoke("aaaaaaaaaaaa".into()),
                None,
                None,
            )
            .unwrap();
        let response = routed_request(gateway.clone(), &token, true).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_ne!(error_code(response).await, "envelope_stale");
        assert_eq!(backend.requests.lock().unwrap().len(), 1);
        assert_eq!(gateway.feed.current().unwrap().generation(), 3);
    }

    async fn request_with_body(
        gateway: Arc<Gateway>,
        token: &str,
        write: bool,
        body: Body,
    ) -> Response {
        gateway
            .forward(
                Request::builder()
                    .method(Method::POST)
                    .uri(if write {
                        "/v1/collections"
                    } else {
                        "/v1/collections/docs/search"
                    })
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body)
                    .unwrap(),
            )
            .await
            .unwrap_or_else(IntoResponse::into_response)
    }

    #[tokio::test]
    async fn reader_response_with_matching_identity_is_returned_unchanged() {
        let writer = upstream(StatusCode::OK, HeaderMap::new(), Duration::ZERO).await;
        let reader = upstream(StatusCode::ACCEPTED, reader_headers(), Duration::ZERO).await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        // The subject is the reader's identity, not the upstream timeout: under CPU load the
        // local round trip can outlast the helpers' 100 ms and answer backend_timeout.
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
        let response = routed_request(gateway, &token, false).await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        for (name, value) in &reader_headers() {
            assert_eq!(response.headers().get(name), Some(value));
        }
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            "backend answer"
        );
        assert!(writer.requests.lock().unwrap().is_empty());
        assert_eq!(reader.requests.lock().unwrap().len(), 1);
    }

    /// `upstream_timeout` bounds both the reader and the writer attempt; it is per call because
    /// the head-timeout test needs the short 100 ms that a loaded machine can outlast.
    async fn assert_reader_fallback(
        status: StatusCode,
        headers: HeaderMap,
        delay: Duration,
        upstream_timeout: Duration,
    ) {
        // A writer's 503 is final even when its headers would fail reader validation.
        let writer = upstream(
            StatusCode::SERVICE_UNAVAILABLE,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(status, headers, delay).await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = upstream_timeout;
        let response = routed_request(gateway, &token, false).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let writer_requests = writer.requests.lock().unwrap();
        let reader_requests = reader.requests.lock().unwrap();
        assert_eq!(writer_requests.len(), 1);
        assert_eq!(reader_requests.len(), 1);
        assert_eq!(writer_requests[0].1, reader_requests[0].1);
        assert_eq!(writer_requests[0].1, r#"{"limit":3}"#);
        for request in [&writer_requests[0], &reader_requests[0]] {
            assert!(request.0.contains_key(principal_envelope::HEADER));
            assert!(!request.0.contains_key(header::AUTHORIZATION));
        }
    }

    #[tokio::test]
    async fn reader_503_falls_back_to_writer_once() {
        assert_reader_fallback(
            StatusCode::SERVICE_UNAVAILABLE,
            reader_headers(),
            Duration::ZERO,
            Duration::from_millis(100),
        )
        .await;
    }

    #[tokio::test]
    async fn missing_or_mismatched_reader_lineage_falls_back_to_writer() {
        // The subject is the lineage check, not the upstream timeout: under CPU load the local
        // round trips can outlast the helpers' 100 ms and answer backend_timeout.
        let timeout = Duration::from_secs(10);
        for lineage in [None, Some("0000000000005678")] {
            let mut headers = reader_headers();
            headers.remove("x-vlite-lineage");
            if let Some(lineage) = lineage {
                headers.insert("x-vlite-lineage", lineage.parse().unwrap());
            }
            assert_reader_fallback(StatusCode::OK, headers, Duration::ZERO, timeout).await;
        }
    }

    #[tokio::test]
    async fn missing_mismatched_or_invalid_reader_binding_generation_falls_back_to_writer() {
        for generation in [None, Some("4"), Some("invalid")] {
            let mut headers = reader_headers();
            headers.remove("x-vlite-binding-generation");
            if let Some(generation) = generation {
                headers.insert("x-vlite-binding-generation", generation.parse().unwrap());
            }
            assert_reader_fallback(
                StatusCode::OK,
                headers,
                Duration::ZERO,
                Duration::from_millis(100),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn reader_response_head_timeout_falls_back_to_writer() {
        // The subject is the head timeout, so it stays short: the reader's 1 s head outlasts it.
        assert_reader_fallback(
            StatusCode::OK,
            reader_headers(),
            Duration::from_secs(1),
            Duration::from_millis(100),
        )
        .await;
    }

    #[tokio::test]
    async fn reader_connection_refusal_falls_back_to_writer() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let reader = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader,
            control_state::ReadRouting::Readers,
        );
        assert_eq!(
            routed_request(gateway, &token, false).await.status(),
            StatusCode::OK
        );
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn writes_and_writer_only_reads_never_touch_the_reader() {
        for (routing, write) in [
            (control_state::ReadRouting::Readers, true),
            (control_state::ReadRouting::WriterOnly, false),
        ] {
            let writer = upstream(
                StatusCode::OK,
                map(&[("x-vlite-epoch", "5")]),
                Duration::ZERO,
            )
            .await;
            let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let (gateway, token) = routed_gateway(&writer.endpoint, &reader.endpoint, routing);
            let response = routed_request(gateway, &token, write).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(!response.headers().contains_key("x-vlite-lineage"));
            assert_eq!(writer.requests.lock().unwrap().len(), 1);
            assert!(reader.requests.lock().unwrap().is_empty());
        }
    }

    pub(super) fn map(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(
                HeaderName::from_static(name),
                axum::http::HeaderValue::from_static(value),
            );
        }
        headers
    }

    async fn assert_epoch_refusal(response: Response, write: bool) {
        assert_eq!(
            response.status(),
            if write {
                StatusCode::BAD_GATEWAY
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            }
        );
        assert!(!response.headers().contains_key("x-vlite-epoch"));
        let body = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert!(
            !body
                .windows(b"backend answer".len())
                .any(|part| part == b"backend answer")
        );
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["error"]["code"],
            if write {
                "write_outcome_unknown"
            } else {
                "backend_epoch_stale"
            }
        );
    }

    #[tokio::test]
    async fn gateway_checks_epoch_before_stream() {
        // HTTP normalizes field-edge whitespace; the parser test covers it directly.
        let cases = [
            (map(&[]), false),
            (map(&[("x-vlite-epoch", "4")]), false),
            (map(&[("x-vlite-epoch", "05")]), false),
            (map(&[("x-vlite-epoch", "+5")]), false),
            (map(&[("x-vlite-epoch", "5 5")]), false),
            (map(&[("x-vlite-epoch", "5,5")]), false),
            (
                map(&[("x-vlite-epoch", "5"), ("x-vlite-epoch", "5")]),
                false,
            ),
            (map(&[("x-vlite-epoch", "0")]), false),
            (map(&[("x-vlite-epoch", "18446744073709551616")]), false),
            (map(&[("x-vlite-epoch", "5")]), true),
            (map(&[("x-vlite-epoch", "6")]), true),
        ];
        for (headers, accepted) in cases {
            let writer = upstream(StatusCode::ACCEPTED, headers.clone(), Duration::ZERO).await;
            let (mut gateway, token) = routed_gateway(
                &writer.endpoint,
                &writer.endpoint,
                control_state::ReadRouting::WriterOnly,
            );
            // The subject is the epoch check, not the upstream timeout: under CPU load the
            // local round trip can outlast the helpers' 100 ms and answer backend_timeout.
            Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
            let response = routed_request(gateway, &token, false).await;
            if accepted {
                assert_eq!(response.status(), StatusCode::ACCEPTED);
                assert_eq!(
                    response.headers().get("x-vlite-epoch"),
                    headers.get("x-vlite-epoch")
                );
                assert_eq!(
                    axum::body::to_bytes(response.into_body(), 1024)
                        .await
                        .unwrap(),
                    "backend answer"
                );
            } else {
                assert_epoch_refusal(response, false).await;
            }
            assert_eq!(writer.requests.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn gateway_epoch_refusal_never_retries_write() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "4")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        assert_epoch_refusal(routed_request(gateway, &token, true).await, true).await;
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
        assert!(reader.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn stale_missing_or_invalid_reader_epoch_falls_back_to_writer() {
        // The subject is the epoch check, not the upstream timeout: under CPU load the local
        // round trips can outlast the helpers' 100 ms and answer backend_timeout.
        let timeout = Duration::from_secs(10);
        for epoch in [None, Some("4"), Some("05"), Some("malformed")] {
            let mut headers = reader_headers();
            headers.remove("x-vlite-epoch");
            if let Some(epoch) = epoch {
                headers.insert("x-vlite-epoch", epoch.parse().unwrap());
            }
            assert_reader_fallback(StatusCode::OK, headers, Duration::ZERO, timeout).await;
        }
        let mut nominated = reader_headers();
        nominated.insert("connection", "x-vlite-epoch".parse().unwrap());
        assert_reader_fallback(StatusCode::OK, nominated, Duration::ZERO, timeout).await;
    }

    #[tokio::test]
    async fn reader_epoch_fallback_still_checks_the_writer_stamp() {
        let writer = upstream(StatusCode::OK, HeaderMap::new(), Duration::ZERO).await;
        let mut headers = reader_headers();
        headers.insert("x-vlite-epoch", "4".parse().unwrap());
        let reader = upstream(StatusCode::OK, headers, Duration::ZERO).await;
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        assert_epoch_refusal(routed_request(gateway, &token, false).await, false).await;
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
        assert_eq!(reader.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn gateway_strips_forged_epoch_request() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &writer.endpoint,
            control_state::ReadRouting::WriterOnly,
        );
        let response = gateway
            .forward(
                Request::builder()
                    .uri("/v1/collections")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header("X-VLite-Epoch", "99")
                    .header("x-vlite-custom", "preserved")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let requests = writer.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(!requests[0].0.contains_key("x-vlite-epoch"));
        assert_eq!(requests[0].0.get("x-vlite-custom").unwrap(), "preserved");
    }

    #[tokio::test]
    async fn gateway_connection_nominated_epoch_refused() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5"), ("connection", "x-vlite-epoch")]),
            Duration::ZERO,
        )
        .await;
        let (gateway, token) = routed_gateway(
            &writer.endpoint,
            &writer.endpoint,
            control_state::ReadRouting::WriterOnly,
        );
        assert_epoch_refusal(routed_request(gateway, &token, false).await, false).await;
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn gateway_directory_advance_raises_expected_epoch() {
        for write in [false, true] {
            let response = reply_after_directory_change(write, |mut record| {
                record.epoch = Some(6);
                Some(record)
            })
            .await;
            assert_epoch_refusal(response, write).await;
        }
    }

    #[tokio::test]
    async fn gateway_same_epoch_refresh_preserves_inflight_write_success() {
        let response = reply_after_directory_change(true, Some).await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(response.headers()["x-vlite-epoch"], "5");
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            "backend answer"
        );
    }

    #[tokio::test]
    async fn gateway_directory_removal_or_lineage_change_fails_closed() {
        for write in [false, true] {
            let removed = reply_after_directory_change(write, |_| None).await;
            assert_epoch_refusal(removed, write).await;
            let replaced = reply_after_directory_change(write, |mut record| {
                record.lineage = 0x5678;
                Some(record)
            })
            .await;
            assert_epoch_refusal(replaced, write).await;
        }
    }

    async fn reply_after_directory_change(
        write: bool,
        change: impl FnOnce(control_state::Route) -> Option<control_state::Route>,
    ) -> Response {
        let record = control_state::Route::dedicated_for_test(TENANT, 5);
        held_reply(record, write, |feed, objects, record| {
            let next = change(record.clone());
            publish(objects, next.clone().into_iter().collect());
            assert_eq!(feed.poll_once().unwrap(), 2);
            assert_eq!(feed.current().unwrap().record_for(TENANT), next.as_ref());
        })
        .await
    }

    fn publish(objects: &control_state::Objects, directory: Vec<control_state::Route>) {
        objects
            .update(admin::now_ms() as u64, |snapshot| {
                Ok(snapshot.clone().with_directory(directory.clone()))
            })
            .unwrap();
    }

    /// One request to `record`, routed to a writer that holds it, on a
    /// [`clocked_gateway`]: `during` runs on the admitted generation 1, then
    /// the writer answers `202` stamped epoch 5. Exactly one dispatch.
    async fn held_reply(
        mut record: control_state::Route,
        write: bool,
        during: impl FnOnce(&Feed, &control_state::Objects, &control_state::Route),
    ) -> Response {
        let received = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let writer = upstream_after(StatusCode::ACCEPTED, map(&[("x-vlite-epoch", "5")]), {
            let received = received.clone();
            let release = release.clone();
            move || {
                received.notify_one();
                release.clone().notified_owned()
            }
        })
        .await;
        record.writer = writer.endpoint.clone();
        let (mut gateway, token, objects) = clocked_gateway(record.clone());
        // A gateway timeout also returns write_outcome_unknown. Fail the test first.
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(30);
        let held = async {
            received.notified().await;
            assert_eq!(gateway.feed.current().unwrap().generation(), 1);
            during(&gateway.feed, &objects, &record);
            release.notify_one();
        };
        let (response, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(routed_request(gateway.clone(), &token, write), held)
        })
        .await
        .expect("the writer's answer, not a gateway timeout");
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
        response
    }

    #[tokio::test]
    async fn gateway_expired_control_state_refuses_dedicated_but_not_shared_responses() {
        type During = fn(&Feed, &control_state::Objects, &control_state::Route);
        let cases: [(&str, During, bool); 5] = [
            ("at the inclusive S_ctl", |_, _, _| tick(S_CTL_MS), true),
            (
                "1 ms past S_ctl",
                |feed, objects, _| lapse(feed, objects, Lapse::Expire),
                false,
            ),
            (
                "unreadable clock",
                |feed, objects, _| lapse(feed, objects, Lapse::Unreadable),
                false,
            ),
            (
                "same generation reconfirmed",
                |feed, _, _| {
                    tick(S_CTL_MS);
                    assert_eq!(feed.poll_once().unwrap(), 1);
                    tick(S_CTL_MS);
                },
                true,
            ),
            // Unlike gateway_directory_advance_raises_expected_epoch: the
            // gateway has not polled the advance, so epoch 5 still holds.
            (
                "higher epoch published but not polled",
                |feed, objects, record| {
                    let mut next = record.clone();
                    next.epoch = Some(6);
                    publish(objects, vec![next]);
                    tick(S_CTL_MS);
                    let current = feed.current().unwrap();
                    assert_eq!(current.generation(), 1);
                    assert_eq!(current.record_for(TENANT), Some(record));
                },
                true,
            ),
        ];
        for (name, during, fresh) in cases {
            // A shared route has no epoch: it answers even on lapsed state.
            let shared = (!fresh).then_some((false, false));
            for (dedicated, write) in [(true, false), (true, true)].into_iter().chain(shared) {
                let record = if dedicated {
                    control_state::Route::dedicated_for_test(TENANT, 5)
                } else {
                    control_state::Route::shared_for_test(TENANT)
                };
                let response = held_reply(record, write, during).await;
                if dedicated && !fresh {
                    assert_epoch_refusal(response, write).await;
                    continue;
                }
                let case = format!("{name} dedicated={dedicated} write={write}");
                assert_eq!(response.status(), StatusCode::ACCEPTED, "{case}");
                assert_eq!(response.headers()["x-vlite-epoch"], "5", "{case}");
                assert_eq!(
                    axum::body::to_bytes(response.into_body(), 1024)
                        .await
                        .unwrap(),
                    "backend answer",
                    "{case}"
                );
            }
        }
    }

    #[tokio::test]
    async fn gateway_shared_pool_ignores_epoch_header() {
        for headers in [
            map(&[]),
            map(&[("x-vlite-epoch", "malformed")]),
            map(&[("x-vlite-epoch", "0"), ("x-vlite-epoch", "05")]),
        ] {
            let writer = upstream(StatusCode::ACCEPTED, headers.clone(), Duration::ZERO).await;
            let mut record = control_state::Route::shared_for_test(TENANT);
            record.writer = writer.endpoint.clone();
            let (gateway, token, _) = gateway_with_route(record);
            let response = routed_request(gateway, &token, false).await;
            assert_eq!(response.status(), StatusCode::ACCEPTED);
            assert_eq!(
                response
                    .headers()
                    .get_all("x-vlite-epoch")
                    .iter()
                    .collect::<Vec<_>>(),
                headers.get_all("x-vlite-epoch").iter().collect::<Vec<_>>()
            );
            assert_eq!(
                axum::body::to_bytes(response.into_body(), 1024)
                    .await
                    .unwrap(),
                "backend answer"
            );
        }
    }

    #[test]
    fn forwarded_requests_carry_no_caller_authority_or_hop_headers() {
        let incoming = map(&[
            ("authorization", "Bearer vlk_x"),
            ("cookie", "s=1"),
            ("x-vlite-principal", "forged"),
            ("forwarded", "for=1.2.3.4"),
            ("x-forwarded-for", "1.2.3.4"),
            ("x-real-ip", "1.2.3.4"),
            ("host", "evil"),
            ("connection", "keep-alive, x-secret"),
            ("x-secret", "nominated"),
            ("keep-alive", "timeout=5"),
            ("proxy-authorization", "Basic x"),
            ("te", "trailers"),
            ("transfer-encoding", "chunked"),
            ("upgrade", "h2c"),
            ("expect", "100-continue"),
            ("content-length", "3"),
            ("content-type", "application/json"),
            ("accept", "application/json"),
            ("x-request-id", "r1"),
        ]);
        let forwarded = request_headers(&incoming);
        let names: Vec<&str> = forwarded.keys().map(HeaderName::as_str).collect();
        assert_eq!(names, ["content-type", "accept", "x-request-id"]);

        let response = response_headers(&map(&[
            ("set-cookie", "s=1"),
            ("connection", "x-hop"),
            ("x-hop", "1"),
            ("transfer-encoding", "chunked"),
            ("content-type", "application/json"),
            ("content-length", "2"),
            ("retry-after", "1"),
        ]));
        let names: Vec<&str> = response.keys().map(HeaderName::as_str).collect();
        assert_eq!(names, ["content-type", "content-length", "retry-after"]);
    }

    /// A one-shot HTTP/1.1 backend that sends its head, then `chunks` four-byte
    /// chunks `gap` apart, and then either ends the body or stalls.
    async fn trickle(chunks: usize, gap: Duration, stall: bool) -> reqwest::Response {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0u8; 1024]).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
                .await;
            for _ in 0..chunks {
                tokio::time::sleep(gap).await;
                let _ = socket.write_all(b"4\r\nabcd\r\n").await;
            }
            if stall {
                tokio::time::sleep(Duration::from_secs(30)).await;
            } else {
                let _ = socket.write_all(b"0\r\n\r\n").await;
            }
        });
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}/"))
            .send()
            .await
            .unwrap()
    }

    fn permit() -> tokio::sync::OwnedSemaphorePermit {
        Arc::new(tokio::sync::Semaphore::new(1))
            .try_acquire_owned()
            .unwrap()
    }

    async fn next_piece(relay: &mut Relay) -> Option<Result<Bytes, std::io::Error>> {
        tokio::time::timeout(Duration::from_secs(5), tokio_stream::StreamExt::next(relay))
            .await
            .expect("the relay answers promptly")
    }

    pub(super) async fn error_code(response: Response) -> String {
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        body["error"]["code"].as_str().unwrap().to_owned()
    }

    /// Waits until every slot of `semaphore` is free again.
    async fn released(semaphore: &Semaphore, slots: usize, within: Duration) {
        let deadline = std::time::Instant::now() + within;
        while semaphore.available_permits() < slots {
            assert!(
                std::time::Instant::now() < deadline,
                "the in-flight slot was not released"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_streamed_body_longer_than_the_timeout_arrives_intact() {
        // 8 chunks 100 ms apart take about 800 ms, twice the 400 ms timeout;
        // no single wait comes near it.
        let upstream = trickle(8, Duration::from_millis(100), false).await;
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(4);
        let (_cancel, cancel_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(pump(
            upstream,
            sender,
            Duration::from_millis(400),
            cancel_rx,
            permit(),
            Operation::Read,
        ));
        let mut relay = Relay::new(receiver);
        let mut body = Vec::new();
        while let Some(piece) = next_piece(&mut relay).await {
            body.extend_from_slice(&piece.expect("no piece fails"));
        }
        assert_eq!(body, b"abcd".repeat(8));
    }

    #[tokio::test]
    async fn a_stalled_stream_is_cut_short_after_the_timeout() {
        let upstream = trickle(1, Duration::from_millis(10), true).await;
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(4);
        let (_cancel, cancel_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(pump(
            upstream,
            sender,
            Duration::from_millis(300),
            cancel_rx,
            permit(),
            Operation::Write,
        ));
        let mut relay = Relay::new(receiver);
        assert_eq!(next_piece(&mut relay).await.unwrap().unwrap(), "abcd");
        assert!(next_piece(&mut relay).await.unwrap().is_err());
        assert!(next_piece(&mut relay).await.is_none());
    }

    #[tokio::test]
    async fn a_drain_cancel_cuts_a_stream_short_and_frees_its_slot() {
        let upstream = trickle(1, Duration::from_millis(10), true).await;
        let in_flight = Arc::new(Semaphore::new(1));
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(4);
        let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(pump(
            upstream,
            sender,
            Duration::from_secs(30),
            cancel_rx,
            in_flight.clone().try_acquire_owned().unwrap(),
            Operation::Read,
        ));
        let mut relay = Relay::new(receiver);
        assert_eq!(next_piece(&mut relay).await.unwrap().unwrap(), "abcd");
        cancel.send_replace(true);
        assert!(next_piece(&mut relay).await.unwrap().is_err());
        assert!(next_piece(&mut relay).await.is_none());
        released(&in_flight, 1, Duration::from_secs(2)).await;
    }

    #[tokio::test]
    async fn a_clean_drain_does_not_cancel_a_pump_waiting_to_deliver_end() {
        let upstream = reqwest::Response::from(axum::http::Response::new("abcd"));
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(1);
        let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
        let in_flight = Arc::new(Semaphore::new(1));
        let copy = pump(
            upstream,
            sender,
            Duration::from_secs(5),
            cancel_rx,
            in_flight.clone().try_acquire_owned().unwrap(),
            Operation::Write,
        );
        tokio::pin!(copy);
        // Fill the relay with the complete Content-Length body, then suspend
        // the pump while it is trying to enqueue End into the full channel.
        std::future::poll_fn(|cx| {
            assert!(copy.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        let mut server = tokio::spawn(async { Ok(()) });
        drain_server(
            &mut server,
            &cancel,
            Duration::from_secs(5),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
        let mut relay = Relay::new(receiver);
        assert_eq!(next_piece(&mut relay).await.unwrap().unwrap(), "abcd");
        copy.await;
        assert!(
            next_piece(&mut relay).await.is_none(),
            "a clean drain must let the suspended pump deliver End"
        );
        assert!(
            !*cancel.borrow(),
            "only a drain timeout signals cancellation"
        );
        assert_eq!(in_flight.available_permits(), 1);
    }

    #[tokio::test]
    async fn a_drain_timeout_logs_cancellation_and_truncates_the_body() {
        let upstream = reqwest::Response::from(axum::http::Response::new("abcd"));
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(1);
        let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
        let copy = pump(
            upstream,
            sender,
            Duration::from_secs(5),
            cancel_rx,
            permit(),
            Operation::Write,
        );
        tokio::pin!(copy);
        std::future::poll_fn(|cx| {
            assert!(copy.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        let since = super::super::logs::buffer().stats().2;
        let mut server = tokio::spawn(std::future::pending::<std::io::Result<()>>());
        drain_server(&mut server, &cancel, Duration::ZERO, Duration::ZERO)
            .await
            .unwrap();
        copy.await;
        let mut relay = Relay::new(receiver);
        assert_eq!(next_piece(&mut relay).await.unwrap().unwrap(), "abcd");
        assert!(next_piece(&mut relay).await.unwrap().is_err());
        assert!(next_piece(&mut relay).await.is_none());
        let events = super::super::logs::buffer().snapshot().0;
        assert!(events.iter().any(|entry| {
            entry.seq > since
                && entry.fields["event"] == "drain_cancelled"
                && entry.fields["phase"] == "response_body"
                && entry.fields["operation"] == "write"
        }));
        assert!(server.await.unwrap_err().is_cancelled());
    }

    #[tokio::test]
    async fn a_client_that_stops_reading_frees_its_slot() {
        let upstream = trickle(16, Duration::from_millis(5), false).await;
        let in_flight = Arc::new(Semaphore::new(1));
        let (sender, receiver) = tokio::sync::mpsc::channel::<Piece>(1);
        let (_cancel, cancel_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(pump(
            upstream,
            sender,
            Duration::from_millis(200),
            cancel_rx,
            in_flight.clone().try_acquire_owned().unwrap(),
            Operation::Read,
        ));
        // The relay stays open but is never read.
        let _relay = Relay::new(receiver);
        released(&in_flight, 1, Duration::from_secs(2)).await;
    }

    #[tokio::test]
    async fn a_stalled_request_body_times_out_and_frees_its_slot() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        Arc::get_mut(&mut gateway).unwrap().in_flight = Arc::new(Semaphore::new(1));
        let (body_tx, body_rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
        body_tx
            .send(Ok(Bytes::from_static(b"{\"na")))
            .await
            .unwrap();
        let body = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(body_rx));
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            request_with_body(gateway.clone(), &token, true, body),
        )
        .await
        .expect("a stalled body is refused promptly");
        assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
        assert_eq!(error_code(response).await, "request_body_timeout");
        assert!(writer.requests.lock().unwrap().is_empty());
        drop(body_tx);
        // The only slot is free again: the next request is not `overloaded`.
        let response = routed_request(gateway, &token, true).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(writer.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_drain_cancel_refuses_a_request_still_receiving_its_body() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(5);
        let (body_tx, body_rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
        let body = Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(body_rx));
        let forwarded = tokio::spawn({
            let gateway = gateway.clone();
            async move { request_with_body(gateway, &token, true, body).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        gateway.cancel.send_replace(true);
        let response = tokio::time::timeout(Duration::from_secs(1), forwarded)
            .await
            .expect("the cancel ends the request promptly")
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error_code(response).await, "draining");
        assert!(writer.requests.lock().unwrap().is_empty());
        drop(body_tx);
    }

    thread_local! {
        /// This test thread's feed clock in ms; `None` is unreadable. The
        /// default `#[tokio::test]` runtime runs the gateway, its request body
        /// and the test upstreams all on this thread.
        static FEED_CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    }

    fn feed_clock() -> Option<u64> {
        FEED_CLOCK.get()
    }

    /// Moves this thread's feed clock on by `ms`.
    fn tick(ms: u64) {
        FEED_CLOCK.set(Some(FEED_CLOCK.get().unwrap() + ms));
    }

    const S_CTL_MS: u64 = 5_000;

    /// A gateway routed to `writer` and an opted-in `reader` on a
    /// [`clocked_gateway`].
    fn s_ctl_gateway(writer: &str, reader: &str) -> (Arc<Gateway>, String, control_state::Objects) {
        let mut record = control_state::Route::dedicated_for_test(TENANT, 5);
        record.writer = writer.to_owned();
        record.reader = Some(reader.to_owned());
        record.read_routing = control_state::ReadRouting::Readers;
        clocked_gateway(record)
    }

    /// A gateway on `record` and a feed with S_ctl [`S_CTL_MS`] on this
    /// thread's reset [`feed_clock`] (nothing polls it in the background),
    /// confirmed at generation 1.
    fn clocked_gateway(
        record: control_state::Route,
    ) -> (Arc<Gateway>, String, control_state::Objects) {
        let (mut gateway, token, objects) = gateway_with_route(record);
        FEED_CLOCK.set(Some(1_000_000));
        let settings = Arc::get_mut(&mut gateway).unwrap();
        let feed = Feed::new(objects.clone(), S_CTL_MS, 10).unwrap();
        settings.feed = Arc::new(feed.with_clock(feed_clock));
        assert_eq!(settings.feed.poll_once().unwrap(), 1);
        settings.upstream_timeout = Duration::from_secs(10);
        (gateway, token, objects)
    }

    /// Publishes and polls the next generation, as the poll thread would.
    fn advance_generation(objects: &control_state::Objects, feed: &Feed) {
        objects
            .update(admin::now_ms() as u64, |snapshot| Ok(snapshot.clone()))
            .unwrap();
        feed.poll_once().unwrap();
    }

    /// How an admitted request's snapshot stops being usable.
    #[derive(Clone, Copy, Debug)]
    enum Lapse {
        /// S_ctl passes: still fresh at the inclusive bound, stale 1 ms on.
        Expire,
        /// The feed clock can no longer be read.
        Unreadable,
        /// The next generation is published and confirmed.
        Supersede,
    }

    /// Checks the request was admitted on a fresh generation 1, then lapses it.
    fn lapse(feed: &Feed, objects: &control_state::Objects, lapse: Lapse) {
        assert_eq!(feed.current().unwrap().generation(), 1, "admitted fresh");
        match lapse {
            Lapse::Expire => {
                tick(S_CTL_MS);
                assert_eq!(feed.current().unwrap().generation(), 1);
                tick(1);
            }
            Lapse::Unreadable => FEED_CLOCK.set(None),
            Lapse::Supersede => advance_generation(objects, feed),
        }
    }

    /// A one-piece request body whose first poll, which the gateway makes only
    /// after it admitted the request on its snapshot, first runs `during`; the
    /// flag records that it was received.
    fn body_after(during: impl FnOnce() + Send + 'static) -> (Body, Arc<AtomicBool>) {
        let received = Arc::new(AtomicBool::new(false));
        let flag = received.clone();
        let mut during = Some(during);
        let body = Body::from_stream(tokio_stream::StreamExt::map(
            tokio_stream::iter([Bytes::from_static(br#"{"limit":3}"#)]),
            move |piece| {
                if let Some(during) = during.take() {
                    during();
                }
                flag.store(true, Ordering::SeqCst);
                Ok::<_, std::io::Error>(piece)
            },
        ));
        (body, received)
    }

    async fn stale_refusal(response: Response) -> String {
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["error"]["code"], "control_state_stale", "{body}");
        body["error"]["message"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn an_expired_or_superseded_snapshot_after_the_body_wait_refuses_dispatch() {
        for how in [Lapse::Expire, Lapse::Unreadable, Lapse::Supersede] {
            for write in [false, true] {
                let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
                let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
                let (gateway, token, objects) = s_ctl_gateway(&writer.endpoint, &reader.endpoint);
                let feed = gateway.feed.clone();
                let (body, received) = body_after(move || lapse(&feed, &objects, how));
                let response = request_with_body(gateway.clone(), &token, write, body).await;
                let case = format!("{how:?} write={write}");
                assert!(received.load(Ordering::SeqCst), "{case}: body received");
                assert_eq!(writer.requests.lock().unwrap().len(), 0, "{case}");
                assert_eq!(reader.requests.lock().unwrap().len(), 0, "{case}");
                let message = stale_refusal(response).await;
                let superseded = matches!(how, Lapse::Supersede);
                assert_eq!(message.contains("changed"), superseded, "{case}: {message}");
                if superseded {
                    assert_eq!(gateway.feed.current().unwrap().generation(), 2);
                }
            }
        }
    }

    #[tokio::test]
    async fn a_same_generation_refresh_during_the_body_wait_still_dispatches() {
        let writer = upstream(
            StatusCode::CREATED,
            map(&[("x-vlite-epoch", "5")]),
            Duration::ZERO,
        )
        .await;
        let reader = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
        let (gateway, token, _) = s_ctl_gateway(&writer.endpoint, &reader.endpoint);
        let feed = gateway.feed.clone();
        // Twice S_ctl in all, each bound reached exactly and the first
        // renewed by a confirmation of the same generation.
        let (body, received) = body_after(move || {
            assert_eq!(feed.current().unwrap().generation(), 1, "admitted fresh");
            tick(S_CTL_MS);
            assert_eq!(feed.poll_once().unwrap(), 1);
            tick(S_CTL_MS);
            assert_eq!(feed.current().unwrap().generation(), 1);
        });
        let response = request_with_body(gateway, &token, true, body).await;
        assert!(received.load(Ordering::SeqCst));
        assert_eq!(response.status(), StatusCode::CREATED);
        let requests = writer.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].1, r#"{"limit":3}"#);
    }

    /// The gateway's feed and control-state objects, and how the reader
    /// lapses the gateway's snapshot (`None`: it does not).
    type ReaderWait = Arc<std::sync::OnceLock<(Arc<Feed>, control_state::Objects, Option<Lapse>)>>;

    /// A reader answering 503, a writer-fallback signal, after it lapsed the
    /// gateway's snapshot.
    async fn lapsing_reader(during: ReaderWait) -> Upstream {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let router = Router::new().fallback(move |request: Request| {
            let captured = captured.clone();
            let during = during.clone();
            async move {
                let (parts, body) = request.into_parts();
                let body = axum::body::to_bytes(body, 1024).await.unwrap();
                captured.lock().unwrap().push((parts.headers, body));
                let (feed, objects, how) = during.get().unwrap();
                if let Some(how) = how {
                    lapse(feed, objects, *how);
                }
                (StatusCode::SERVICE_UNAVAILABLE, reader_headers(), "busy")
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Upstream {
            endpoint,
            requests,
            task,
        }
    }

    #[tokio::test]
    async fn reader_fallback_on_an_expired_or_superseded_snapshot_never_sends_to_the_writer() {
        for how in [
            None,
            Some(Lapse::Expire),
            Some(Lapse::Unreadable),
            Some(Lapse::Supersede),
        ] {
            let writer = upstream(StatusCode::OK, reader_headers(), Duration::ZERO).await;
            let during = ReaderWait::default();
            let reader = lapsing_reader(during.clone()).await;
            let (gateway, token, objects) = s_ctl_gateway(&writer.endpoint, &reader.endpoint);
            assert!(during.set((gateway.feed.clone(), objects, how)).is_ok());
            let response = routed_request(gateway, &token, false).await;
            assert_eq!(reader.requests.lock().unwrap().len(), 1, "{how:?}");
            // Unlapsed, the reader's 503 does fall back to the writer.
            let sent = usize::from(how.is_none());
            assert_eq!(writer.requests.lock().unwrap().len(), sent, "{how:?}");
            let Some(how) = how else {
                assert_eq!(response.status(), StatusCode::OK);
                continue;
            };
            let message = stale_refusal(response).await;
            let superseded = matches!(how, Lapse::Supersede);
            assert_eq!(
                message.contains("changed"),
                superseded,
                "{how:?}: {message}"
            );
        }
    }

    #[tokio::test]
    async fn a_drain_cancel_before_the_first_send_poll_is_not_an_unknown_write() {
        let (cancel, mut cancel_rx) = tokio::sync::watch::channel(true);
        let send = std::future::poll_fn(|_| -> std::task::Poll<()> {
            panic!("a cancelled request must not be dispatched");
        });
        let response = dispatch(
            send,
            Duration::from_secs(1),
            &mut cancel_rx,
            Operation::Write,
        )
        .await
        .unwrap_err()
        .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error_code(response).await, "draining");
        drop(cancel);
    }

    #[tokio::test]
    async fn a_drain_cancel_after_the_first_send_poll_is_an_unknown_write() {
        let (cancel, mut cancel_rx) = tokio::sync::watch::channel(false);
        let polls = std::cell::Cell::new(0);
        let send = std::future::poll_fn(|_| -> std::task::Poll<()> {
            polls.set(polls.get() + 1);
            cancel.send_replace(true);
            std::task::Poll::Pending
        });
        let response = dispatch(
            send,
            Duration::from_secs(1),
            &mut cancel_rx,
            Operation::Write,
        )
        .await
        .unwrap_err()
        .into_response();
        assert_eq!(polls.get(), 1);
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(error_code(response).await, "write_outcome_unknown");
    }

    #[tokio::test]
    async fn drain_settle_waits_for_the_http_error_body_after_handler_permits_are_free() {
        let writer = upstream(
            StatusCode::OK,
            map(&[("x-vlite-epoch", "5")]),
            Duration::from_secs(5),
        )
        .await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &writer.endpoint,
            control_state::ReadRouting::Readers,
        );
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
        let generated = Arc::new(tokio::sync::Notify::new());
        let flush = Arc::new(tokio::sync::Notify::new());
        let router = Router::new().fallback({
            let gateway = gateway.clone();
            let generated = generated.clone();
            let flush = flush.clone();
            move |request: Request| {
                let gateway = gateway.clone();
                let generated = generated.clone();
                let flush = flush.clone();
                async move {
                    let response = handle(State(gateway), request).await;
                    let (parts, body) = response.into_parts();
                    let bytes = axum::body::to_bytes(body, 4096).await.unwrap();
                    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
                    tokio::spawn(async move {
                        generated.notify_one();
                        flush.notified().await;
                        tx.send(Ok(bytes)).await.unwrap();
                    });
                    Response::from_parts(
                        parts,
                        Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx)),
                    )
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, mut stop_rx) = tokio::sync::watch::channel(false);
        let mut server = tokio::spawn(
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    stop_rx.wait_for(|stop| *stop).await.unwrap();
                })
                .into_future(),
        );
        let client = tokio::spawn(async move {
            reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap()
                .post(format!("http://{address}/v1/collections"))
                .bearer_auth(token)
                .body(r#"{"name":"docs"}"#)
                .send()
                .await
                .unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while writer.requests.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the write was not dispatched");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        stop.send_replace(true);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut server)
                .await
                .is_err()
        );
        let settling = tokio::spawn({
            let gateway = gateway.clone();
            async move { cancel_and_settle(&mut server, &gateway.cancel, Duration::from_secs(2)).await }
        });
        tokio::time::timeout(Duration::from_secs(1), generated.notified())
            .await
            .expect("cancellation produces an HTTP error");
        assert_eq!(gateway.in_flight.available_permits(), 8);
        assert!(
            !settling.is_finished(),
            "permits do not prove HTTP completion"
        );
        flush.notify_one();
        assert!(matches!(settling.await.unwrap(), Some(Ok(Ok(())))));
        let response = client.await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            "write_outcome_unknown"
        );
    }

    #[tokio::test]
    async fn drain_settle_aborts_only_after_its_deadline() {
        let (cancel, _) = tokio::sync::watch::channel(false);
        let mut server = tokio::spawn(std::future::pending::<std::io::Result<()>>());
        let settle = Duration::from_millis(20);
        let started = Instant::now();
        assert!(
            cancel_and_settle(&mut server, &cancel, settle)
                .await
                .is_none()
        );
        assert!(*cancel.borrow());
        assert!(started.elapsed() >= settle);
        assert!(server.await.unwrap_err().is_cancelled());
    }

    /// Starts a request against a backend that answers after 5 s, waits
    /// until the backend has it, then cancels.
    async fn cancel_after_send(write: bool) -> (Response, usize, usize) {
        let delay = Duration::from_secs(5);
        let writer = upstream(StatusCode::OK, map(&[("x-vlite-epoch", "5")]), delay).await;
        let reader = upstream(StatusCode::OK, reader_headers(), delay).await;
        let (mut gateway, token) = routed_gateway(
            &writer.endpoint,
            &reader.endpoint,
            control_state::ReadRouting::Readers,
        );
        Arc::get_mut(&mut gateway).unwrap().upstream_timeout = Duration::from_secs(10);
        let forwarded = tokio::spawn({
            let gateway = gateway.clone();
            async move { routed_request(gateway, &token, write).await }
        });
        let target = if write { &writer } else { &reader };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while target.requests.lock().unwrap().is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the backend never got the request"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        gateway.cancel.send_replace(true);
        let response = tokio::time::timeout(Duration::from_secs(1), forwarded)
            .await
            .expect("the cancel ends the request promptly")
            .unwrap();
        let writes = writer.requests.lock().unwrap().len();
        let reads = reader.requests.lock().unwrap().len();
        (response, writes, reads)
    }

    #[tokio::test]
    async fn a_drain_cancel_after_a_write_was_sent_says_the_outcome_is_unknown() {
        let (response, writes, reads) = cancel_after_send(true).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(error_code(response).await, "write_outcome_unknown");
        assert_eq!((writes, reads), (1, 0));
    }

    #[tokio::test]
    async fn a_drain_cancel_after_a_read_was_sent_is_not_retried_on_the_writer() {
        let (response, writes, reads) = cancel_after_send(false).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error_code(response).await, "draining");
        assert_eq!((writes, reads), (0, 1));
    }

    #[tokio::test]
    async fn stopping_the_feed_does_not_wait_out_a_blocked_read() {
        use super::super::cloud_backup::fake::{Memory, Op};
        let memory = Arc::new(Memory::default());
        let feed = Arc::new(
            Feed::new(
                control_state::Objects::new(memory.clone(), "control/state.json"),
                60_000,
                10,
            )
            .unwrap(),
        );
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        memory.hook(Op::Get, "control/state.json", move || {
            entered_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        feed.start(|_| {}).unwrap();
        tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(5)))
            .await
            .unwrap()
            .expect("the poll thread reads");
        let started = std::time::Instant::now();
        stop_feed_within(&feed, Duration::from_millis(200)).await;
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(2),
            "{elapsed:?}"
        );
        release_tx.send(()).unwrap();
    }

    #[test]
    fn upstream_failures_say_whether_anything_was_sent() {
        let answer = |connect, timed_out, operation| {
            let failure = upstream_failure(connect, timed_out, operation);
            (failure.status.as_u16(), failure.code)
        };
        for operation in [Operation::Read, Operation::Write] {
            assert_eq!(answer(true, false, operation), (502, "backend_unavailable"));
            assert_eq!(answer(true, true, operation), (502, "backend_unavailable"));
        }
        assert_eq!(
            answer(false, true, Operation::Read),
            (504, "backend_timeout")
        );
        assert_eq!(
            answer(false, false, Operation::Read),
            (502, "backend_failed")
        );
        for timed_out in [false, true] {
            assert_eq!(
                answer(false, timed_out, Operation::Write),
                (502, "write_outcome_unknown")
            );
        }
    }

    #[test]
    fn only_one_tenant_bearer_credential_is_accepted() {
        assert_eq!(
            tenant_bearer(&map(&[("authorization", "Bearer vlk_a")])),
            Some("vlk_a")
        );
        for headers in [
            map(&[]),
            map(&[("authorization", "Bearer admin-token")]),
            map(&[("authorization", "Basic dmxrXw==")]),
            map(&[
                ("authorization", "Bearer vlk_a"),
                ("authorization", "Bearer vlk_b"),
            ]),
        ] {
            assert_eq!(tenant_bearer(&headers), None);
        }
    }

    #[test]
    fn upstream_urls_keep_the_callers_path_on_the_records_origin() {
        let uri: axum::http::Uri = "/v1/collections/docs/search?limit=3".parse().unwrap();
        let url = upstream_url("http://10.0.0.5:8080/", &uri).unwrap();
        assert_eq!(
            url.as_str(),
            "http://10.0.0.5:8080/v1/collections/docs/search?limit=3"
        );
        let url = upstream_url("https://backend.internal", &uri).unwrap();
        assert_eq!(
            url.as_str(),
            "https://backend.internal/v1/collections/docs/search?limit=3"
        );
        for endpoint in [
            "http://user:pw@backend/",
            "http://backend/prefix",
            "http://backend/?q=1",
            "http://backend/#f",
            "ftp://backend/",
            "file:///etc/passwd",
            "not a url",
        ] {
            let error = upstream_url(endpoint, &uri).unwrap_err();
            assert_eq!(error.code, "tenant_route_invalid", "{endpoint}");
        }
        // An absolute-form request target cannot choose the host.
        let uri: axum::http::Uri = "http://evil.example/v1/collections".parse().unwrap();
        let url = upstream_url("http://backend:1/", &uri).unwrap();
        assert_eq!(url.as_str(), "http://backend:1/v1/collections");
    }

    #[test]
    fn dot_segments_encoded_separators_and_backslashes_are_refused() {
        assert!(safe_path("/v1/collections/docs/vectors/1"));
        for path in [
            "/v1/collections/docs/../admin",
            "/v1/collections/./docs",
            "/v1/collections/%2E%2E/x",
            "/v1/collections/a%2fb",
            "/v1/collections/a%5Cb",
            "/v1\\collections",
            "v1/collections",
        ] {
            assert!(!safe_path(path), "{path}");
        }
    }

    #[test]
    fn edge_buckets_hold_and_refill_exactly_the_share() {
        let buckets = Buckets::new(2);
        let start = Instant::now();
        // Share 2.5: a new bucket admits two, then refills 2.5 a second.
        for _ in 0..2 {
            buckets.take("c1", 2.5, start).unwrap();
        }
        let refused = buckets.take("c1", 2.5, start).unwrap_err();
        assert_eq!(
            (refused.status.as_u16(), refused.code),
            (429, "rate_limited")
        );
        let later = start + Duration::from_millis(400);
        buckets.take("c1", 2.5, later).unwrap();
        assert!(buckets.take("c1", 2.5, later).is_err());
        // Capacity caps refill: after a long idle, still only the share.
        let idle = start + Duration::from_secs(60);
        for _ in 0..2 {
            buckets.take("c1", 2.5, idle).unwrap();
        }
        assert!(buckets.take("c1", 2.5, idle).is_err());
    }

    #[test]
    fn bucket_table_is_bounded_and_evicts_only_full_buckets() {
        let buckets = Buckets::new(2);
        let start = Instant::now();
        buckets.take("a", 1.0, start).unwrap();
        buckets.take("b", 1.0, start).unwrap();
        let refused = buckets.take("c", 1.0, start).unwrap_err();
        assert_eq!(refused.code, "rate_limit_capacity");
        // Once a and b have refilled they are indistinguishable from new.
        let later = start + Duration::from_secs(1);
        buckets.take("c", 1.0, later).unwrap();
        assert!(buckets.take("c", 1.0, later).is_err());
    }

    #[test]
    fn a_share_below_one_request_fails_closed() {
        assert!(gateway::replica_share(1, 2).is_err());
        assert!(gateway::replica_share(2, 0).is_err());
        assert_eq!(gateway::replica_share(2, 2), Ok(1.0));
    }

    #[test]
    fn command_flags_refuse_unknown_duplicate_and_missing_values_without_echo() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        let allowed = &["--a", "--b"];
        let parsed = flags(&args(&["--a", "1", "--b", "2"]), allowed, "u").unwrap();
        assert_eq!(parsed.len(), 2);
        for list in [
            &["--a", "1", "--a", "2"][..],
            &["--c", "secret-value"],
            &["--a"],
            &["secret-value"],
        ] {
            let error = flags(&args(list), allowed, "u").unwrap_err();
            assert!(!error.contains("secret-value"), "{error}");
        }
        assert!(control_state_command(&args(&["rotate"])).is_err());
        assert!(control_state_command(&args(&["publish", "--revoke-credential", "x"])).is_err());
        assert!(
            control_state_command(&args(&[
                "update",
                "--target-file",
                "t",
                "--object",
                "o.json",
                "--admin-dir",
                "d",
                "--suspend-tenant",
                "a",
                "--resume-tenant",
                "a",
            ]))
            .unwrap_err()
            .contains("at most one")
        );
    }

    #[test]
    fn control_state_update_refuses_blind_republishes_and_concurrent_runs() {
        // Security review, finding 1.
        let dir = tempfile::tempdir().unwrap();
        let admin = dir.path().to_str().unwrap();
        let run = |extra: &[&str]| {
            let mut list = vec![
                "update",
                "--target-file",
                "missing-target.json",
                "--object",
                "o.json",
                "--admin-dir",
                admin,
            ];
            list.extend_from_slice(extra);
            let args = list.iter().map(OsString::from).collect::<Vec<_>>();
            control_state_command(&args).unwrap_err()
        };
        assert!(run(&[]).contains("update needs one of"));
        for generation in ["0", "abc", "-1"] {
            let error = run(&["--reimport-if-generation", generation]);
            assert!(error.contains("published generation"), "{error}");
        }
        let error = run(&["--revoke-credential", "x", "--reimport-if-generation", "3"]);
        assert!(error.contains("at most one"), "{error}");

        let held = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.path().join(CONTROL_STATE_LOCK))
            .unwrap();
        held.try_lock().unwrap();
        let error = run(&["--revoke-credential", "aaaaaaaaaaaa"]);
        assert!(error.starts_with("admin_dir_busy"), "{error}");
        drop(held);
        // Free again: the run gets past the lock (and stops at the empty
        // admin directory or the missing target instead).
        let error = run(&["--revoke-credential", "aaaaaaaaaaaa"]);
        assert!(!error.starts_with("admin_dir_busy"), "{error}");
    }
}
