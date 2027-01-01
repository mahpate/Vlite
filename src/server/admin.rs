//! Explicit administration; secrets and filesystem paths never enter responses.
use super::*;
use axum::Extension;
use std::{
    collections::VecDeque,
    io::{Read, Write},
    path::{Path as FilePath, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub(super) enum Role {
    Admin,
    ReadOnly,
    /// Scoped `vlk_` credential; holds no secret.
    Scoped(Arc<super::credentials::Grant>),
}
/// `Role::Scoped`'s name; a gateway dashboard session reports it too
/// (`users::gateway_session`).
pub(super) const SCOPED_ROLE: &str = "scoped";

impl Role {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::ReadOnly => "read_only",
            Self::Scoped(_) => SCOPED_ROLE,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Auth {
    pub admin: Option<BearerToken>,
    pub read_only: Option<BearerToken>,
    admin_file: Option<PathBuf>,
    read_only_file: Option<PathBuf>,
    generation: u64,
    revoked_fingerprints: Vec<String>,
    read_only_revoked: bool,
}

#[derive(Default)]
pub(super) struct AdminState {
    pub auth: Mutex<Auth>,
    audit: Mutex<VecDeque<Value>>,
    maintenance: Mutex<Maintenance>,
    pub directory: Option<PathBuf>,
    /// Scoped credential store; requires an admin token and admin directory.
    pub credentials: Option<Arc<super::credentials::Store>>,
    pub tenants: Option<Arc<super::tenants::Store>>,
    /// Persistent JSON-lines audit log in the admin directory.
    pub audit_log: Option<Arc<super::audit::Log>>,
    /// Dashboard accounts; requires an admin token and admin directory.
    pub users: Option<Arc<super::users::Accounts>>,
    /// Managed compaction (feature-dashboard-compaction). Set once by the
    /// managed runtime; survives generation restarts with this state.
    pub compaction: std::sync::OnceLock<Arc<super::compaction::Coordinator>>,
    /// Azure Blob backup policy runtime (feature-backup-ha). Set once when an
    /// admin directory exists; shared by every generation of this state.
    pub cloud: std::sync::OnceLock<Arc<super::backup_policy::Runtime>>,
}
impl AdminState {
    /// Whether no administration token is configured. A transport that
    /// authenticates from this state then serves every caller as the
    /// administrator (the development mode).
    pub fn is_open(&self) -> bool {
        self.auth
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .admin
            .is_none()
    }

    pub fn record(&self, event: Value) {
        let mut audit = match self.audit.lock() {
            Ok(audit) => audit,
            Err(error) => {
                let _ = internal(error);
                return;
            }
        };
        if audit.len() == 256 {
            audit.pop_front();
        }
        audit.push_back(event);
    }
}

/// Token files are explicit reload sources. The admin directory must be private
/// to the operator; it contains database snapshots and startup selection.
#[derive(Default, Clone)]
pub struct ServerOptions {
    pub admin_token: Option<BearerToken>,
    pub read_only_token: Option<BearerToken>,
    pub admin_token_file: Option<PathBuf>,
    pub read_only_token_file: Option<PathBuf>,
    pub admin_directory: Option<PathBuf>,
    /// Enables automatic maintenance at startup with this interval (10s..1h).
    pub auto_maintenance_interval: Option<Duration>,
    /// Enables scheduled backups at startup (5min..7d); needs the admin directory.
    pub backup_interval: Option<Duration>,
    /// Deletes old generated backups after scheduled runs (off by default).
    pub backup_retention_enabled: bool,
    pub backup_retain_last: Option<usize>,
    pub backup_retain_days: Option<u64>,
    /// Restore drill every N scheduled backups (0 = never; default 1).
    pub backup_drill_every: Option<u64>,
    pub backup_drill_max_bytes: Option<u64>,
    /// Slow-query log threshold (default 500 ms).
    pub slow_query_threshold: Option<Duration>,
    /// In-memory structured log capacity (default 2000 entries; allowed 1..100000).
    pub log_buffer_capacity: Option<usize>,
    /// Active database path, protected from retention.
    pub database_path: Option<PathBuf>,
    /// The REST listener terminates TLS, so session cookies are `Secure`.
    pub https: bool,
    /// The REST listener binds only to loopback; plain-HTTP sign-in stays local.
    pub loopback_only: bool,
    /// A reverse proxy sets `X-Forwarded-Proto`/`X-Forwarded-For`. Allows
    /// password sign-in behind it and enables per-address throttling.
    pub trusted_proxy: bool,
    /// Dashboard session idle timeout (default 30 minutes; 1 minute..24 hours).
    pub session_idle: Option<Duration>,
    /// Dashboard session lifetime (default 8 hours; 1 hour..30 days).
    pub session_lifetime: Option<Duration>,
    /// Creates this super admin at startup when no super admin exists.
    pub admin_username: Option<String>,
    /// File with that super admin's password; read once and never logged.
    pub admin_password_file: Option<PathBuf>,
    /// Strict startup memory binding policy; omitted means no reservations.
    pub memory_bindings_file: Option<PathBuf>,
    /// Marks a configured second listener that cannot yet enforce reservations.
    pub grpc_enabled: bool,
    /// Serve `GET /metrics` and `GET /v1/admin/metrics/summary` while memory
    /// bindings exist (default off). Their database-wide totals then count
    /// memory resources; reserved names stay hidden.
    pub metrics_with_memory: bool,
    #[doc(hidden)]
    pub archive_policy_file: Option<PathBuf>,
    #[doc(hidden)]
    pub archive_runtime_directory: Option<PathBuf>,
}

impl ServerOptions {
    /// Validate roles before creating/opening a database.
    pub fn validate(&self) -> std::io::Result<()> {
        if let Some(path) = &self.archive_policy_file {
            if self.admin_directory.is_some() {
                return Err(std::io::Error::other(
                    "invalid_arguments: --archive-policy-file is for writers without VLITE_ADMIN_DIR; use PUT /v1/admin/cloud-backup",
                ));
            }
            super::backup_policy::read_writer_policy(path)?;
        }
        if self.admin_token.is_none()
            && (self.read_only_token.is_some()
                || self.read_only_token_file.is_some()
                || self.admin_token_file.is_some())
        {
            return Err(std::io::Error::other(
                "token files and read-only authentication require an admin token",
            ));
        }
        if let (Some(a), Some(r)) = (&self.admin_token, &self.read_only_token)
            && bool::from(a.0.ct_eq(&r.0))
        {
            return Err(std::io::Error::other(
                "admin and read-only tokens must differ",
            ));
        }
        if self
            .auto_maintenance_interval
            .is_some_and(|d| !(10..=3600).contains(&d.as_secs()))
        {
            return Err(std::io::Error::other(
                "auto maintenance interval must be 10..3600 seconds",
            ));
        }
        if let Some(interval) = self.backup_interval {
            if !(300..=604_800).contains(&interval.as_secs()) {
                return Err(std::io::Error::other(
                    "backup interval must be 300..604800 seconds",
                ));
            }
            if self.admin_directory.is_none() {
                return Err(std::io::Error::other(
                    "scheduled backups require an admin directory",
                ));
            }
        }
        if self.backup_retention_enabled && self.admin_directory.is_none() {
            return Err(std::io::Error::other(
                "backup retention requires an admin directory",
            ));
        }
        if self
            .backup_retain_last
            .is_some_and(|n| !(1..=100).contains(&n))
        {
            return Err(std::io::Error::other("backup retain-last must be 1..100"));
        }
        if self.backup_retain_days.is_some_and(|d| d > 3650) {
            return Err(std::io::Error::other("backup retain-days must be 0..3650"));
        }
        if self.backup_drill_every.is_some_and(|n| n > 100) {
            return Err(std::io::Error::other("backup drill-every must be 0..100"));
        }
        if self
            .log_buffer_capacity
            .is_some_and(|n| !(1..=100_000).contains(&n))
        {
            return Err(std::io::Error::other(
                "log buffer capacity must be 1..100000",
            ));
        }
        if self
            .slow_query_threshold
            .is_some_and(|d| d.is_zero() || d.as_secs() > 3600)
        {
            return Err(std::io::Error::other(
                "slow query threshold must be 1ms..3600s",
            ));
        }
        if self
            .session_idle
            .is_some_and(|d| !(60..=86_400).contains(&d.as_secs()))
        {
            return Err(std::io::Error::other(
                "session idle timeout must be 60..86400 seconds",
            ));
        }
        if self
            .session_lifetime
            .is_some_and(|d| !(3600..=2_592_000).contains(&d.as_secs()))
        {
            return Err(std::io::Error::other(
                "session lifetime must be 3600..2592000 seconds",
            ));
        }
        if self.session_idle.unwrap_or(super::users::DEFAULT_IDLE)
            > self
                .session_lifetime
                .unwrap_or(super::users::DEFAULT_LIFETIME)
        {
            return Err(std::io::Error::other(
                "session idle timeout cannot exceed the session lifetime",
            ));
        }
        if self.admin_username.is_some() != self.admin_password_file.is_some() {
            return Err(std::io::Error::other(
                "the bootstrap admin username and password file must be set together",
            ));
        }
        if self.admin_username.is_some()
            && (self.admin_token.is_none() || self.admin_directory.is_none())
        {
            return Err(std::io::Error::other(
                "a bootstrap admin account requires an admin token and an admin directory",
            ));
        }
        Ok(())
    }
}

/// A configured REST router publishes its tokens and its memory reservations
/// for the gRPC router that is built after it to adopt, so every REST router is
/// built first and the gRPC router last; `docs/GRPC.md` lists what it refuses,
/// the rules of this release, which may change when gRPC serves memory. A
/// refusal before startup writes anything changes nothing. A refusal at
/// publication may come after the engine was set up (for example records
/// written, the admin directory created and the first account seeded, the
/// process-wide log buffer, and the slow-query threshold, schedules and
/// webhooks that the routers of a service share), so the caller closes the
/// service (`Service::close`, which stops the scheduler and the webhook
/// dispatcher) and drops it with every router built from it after any `Err`.
pub fn configured_admin_router(
    service: Service,
    options: ServerOptions,
) -> std::io::Result<Router> {
    options.validate()?;
    configured_with_control(service, options, None)
}

/// Configure before binding the data listener. Disposable writers (DD-009
/// decision 22c) must open fresh attempt state via `Runtime::open_attempt`;
/// archive-before-ack writers must publish their encrypted baseline first.
/// A failed `bind` closes the configured service, which
/// stops its scheduler, webhooks and archive runtime and closes the database,
/// before the error returns. After any `Err` the caller still closes its own
/// service, as for `configured_admin_router`; a second close changes nothing.
pub async fn configure_then_bind<T, F>(
    service: Service,
    options: ServerOptions,
    bind: impl FnOnce() -> F,
) -> std::io::Result<(Router, T)>
where
    F: std::future::Future<Output = std::io::Result<T>>,
{
    let (configured, router) = tokio::task::spawn_blocking(move || {
        options.validate()?;
        configured_service(service, options, None)
    })
    .await
    .map_err(|_| {
        std::io::Error::other("internal_error: archive policy startup stopped unexpectedly")
    })??;
    match bind().await {
        Ok(bound) => Ok((router, bound)),
        Err(error) => {
            drop(router);
            let _ = configured.close().await;
            Err(error)
        }
    }
}

/// Loads the database-independent control state (tokens, accounts and
/// sessions, credentials, tenants, audit log) before any database opens, so
/// sign-in and status work while the database is unavailable (ITEM-020). A
/// malformed store fails closed.
pub(super) fn load_control(options: &ServerOptions) -> std::io::Result<Arc<AdminState>> {
    options.validate()?;
    let directory = options
        .admin_directory
        .clone()
        .map(|p| {
            std::fs::create_dir_all(&p)?;
            std::fs::canonicalize(p)
        })
        .transpose()?;
    // The audit log and credential store live in the private admin directory.
    // Scoped credentials additionally require an admin token: without one
    // every caller is already admin and scoping would be meaningless.
    let audit_log = directory
        .as_deref()
        .map(super::audit::Log::open)
        .transpose()?
        .map(Arc::new);
    let credentials = match (&directory, &options.admin_token) {
        (Some(directory), Some(_)) => Some(Arc::new(super::credentials::Store::load(directory)?)),
        _ => None,
    };
    let tenants = match (&directory, &options.admin_token) {
        (Some(directory), Some(_)) => Some(Arc::new(super::tenants::Store::load(directory)?)),
        _ => None,
    };
    // Accounts share the scoped-credential precondition: without an admin
    // token there is nothing to sign in to.
    let users = match (&directory, &options.admin_token) {
        (Some(directory), Some(_)) => {
            let accounts = super::users::Accounts::load(
                directory,
                &super::users::Settings {
                    idle: options.session_idle.unwrap_or(super::users::DEFAULT_IDLE),
                    lifetime: options
                        .session_lifetime
                        .unwrap_or(super::users::DEFAULT_LIFETIME),
                    https: options.https,
                    loopback_only: options.loopback_only,
                    trusted_proxy: options.trusted_proxy,
                },
            )?;
            if let (Some(username), Some(file), Some(log)) = (
                &options.admin_username,
                &options.admin_password_file,
                audit_log.as_deref(),
            ) {
                accounts.seed(log, username, file)?;
            }
            Some(Arc::new(accounts))
        }
        _ => None,
    };
    Ok(Arc::new(AdminState {
        auth: Mutex::new(Auth::load(options, directory.as_deref())?),
        directory,
        credentials,
        tenants,
        audit_log,
        users,
        ..AdminState::default()
    }))
}

/// `configured_admin_router` around already loaded control state. Every
/// generation of a managed runtime shares one control state, so sessions and
/// reloaded tokens survive a compaction restart.
pub(super) fn configured_with_control(
    service: Service,
    options: ServerOptions,
    control: Option<Arc<AdminState>>,
) -> std::io::Result<Router> {
    configured_service(service, options, control).map(|(_, router)| router)
}

/// `configured_with_control` that also returns the configured service (the
/// one the router serves), which a managed runtime inspects and drains.
pub(super) fn configured_service(
    mut service: Service,
    options: ServerOptions,
    control: Option<Arc<AdminState>>,
) -> std::io::Result<(Service, Router)> {
    service.refuse_after_unconfigured_grpc()?;
    if let Some(path) = &options.memory_bindings_file {
        service = service.with_bindings(read_memory_bindings(path)?);
    }
    // Before startup writes the records of the file: a refused router changes nothing.
    service.refuse_reserving_after_grpc()?;
    if options.grpc_enabled && service.has_bindings() {
        return Err(std::io::Error::other(
            "gRPC listener is disabled while memory bindings are configured",
        ));
    }
    if service.has_bindings() && options.auto_maintenance_interval.is_some() {
        return Err(std::io::Error::other(
            "automatic index maintenance is disabled while memory bindings are configured",
        ));
    }
    let orphans = super::memory::startup(&service)?;
    if !orphans.is_empty() {
        // The database holds memory that the file does not name: it stays
        // reserved with no grants, and the refusals that protect a
        // reservation apply (0.7.1 design note, section 1.4).
        if options.grpc_enabled {
            return Err(std::io::Error::other(
                "gRPC listener is disabled while the database holds reserved memory resources",
            ));
        }
        if options.auto_maintenance_interval.is_some() {
            return Err(std::io::Error::other(
                "automatic index maintenance is disabled while the database holds reserved memory resources",
            ));
        }
        let reserved = service.memory_bindings.with_orphans(&orphans);
        service = service.with_bindings(reserved);
    }
    service = service.with_bindings_source(options.memory_bindings_file.clone());
    service = service.with_metrics_with_memory(options.metrics_with_memory);
    // The records found above reserve resources too.
    service.refuse_reserving_after_grpc()?;
    super::logs::configure(
        options
            .log_buffer_capacity
            .unwrap_or(super::logs::DEFAULT_CAPACITY),
    );
    // Loaded here, after the refusals above, so a refused router writes nothing.
    let control = match control {
        Some(control) => control,
        None => load_control(&options)?,
    };
    let archive_policy = options
        .archive_policy_file
        .as_deref()
        .map(super::backup_policy::read_writer_policy)
        .transpose()?;
    if service.archive_before_ack
        && (archive_policy.is_none()
            || service.writer_fence.is_disposable() != service.writer_attempt.is_some()
            || options.auto_maintenance_interval.is_some()
            || options.grpc_enabled)
    {
        return Err(std::io::Error::other(
            "invalid_arguments: --archive-before-ack needs a REST writer with its claimed archive configuration and no automatic index maintenance",
        ));
    }
    if let Some(policy) = &archive_policy {
        if control.directory.is_some() || service.serve.mode != super::ServeMode::Writer {
            return Err(std::io::Error::other(
                "invalid_arguments: archive policy requires a writer without a managed admin directory",
            ));
        }
        let directory = options.archive_runtime_directory.as_ref().ok_or_else(|| {
            std::io::Error::other(
                "invalid_arguments: archive policy requires a private runtime directory",
            )
        })?;
        // S3's `open_attempt` CR: a disposable writer's runtime opens on its
        // attempt's own backup-state, which it creates, only while that is
        // fresh. Retained state there refuses the start and is kept. Slice
        // C2d: the attempt's work port is installed before the runtime is
        // shared, so every spool and upload it accounts for is the
        // attempt's.
        let runtime = match &service.writer_attempt {
            Some(attempt) if service.archive_before_ack => attempt.open_synchronous(
                &service.writer_fence,
                options.database_path.as_deref(),
                directory,
                policy,
            )?,
            Some(attempt) => super::backup_policy::Runtime::open_attempt(
                directory.clone(),
                attempt.work.attempt(),
            )?
            .with_attempt_work(attempt.work.clone()),
            None => {
                if !directory.try_exists()? {
                    super::cloud_backup::create_private_subdir(directory)?;
                }
                super::backup_policy::Runtime::open(directory.clone())?
            }
        };
        control.cloud.set(Arc::new(runtime)).map_err(|_| {
            std::io::Error::other("invalid_arguments: archive runtime is already configured")
        })?;
    }
    // An invalid persisted cloud policy fails startup instead of silently
    // disabling backups.
    if let Some(directory) = &control.directory
        && control.cloud.get().is_none()
    {
        let runtime = super::backup_policy::Runtime::open(directory.join("cloud-backup"))?;
        let _ = control.cloud.set(Arc::new(runtime));
    }
    let directory = control.directory.clone();
    let audit_log = control.audit_log.clone();
    if let Some(threshold) = options.slow_query_threshold {
        service.metrics.slow_threshold_ns.store(
            threshold.as_nanos().min(u64::MAX as u128) as u64,
            Ordering::Relaxed,
        );
    }
    service
        .ops
        .configure(
            directory.clone(),
            options.database_path.clone(),
            audit_log.clone(),
            &super::ops::Schedule {
                auto_interval: options.auto_maintenance_interval,
                backup_interval: options.backup_interval,
                retention_enabled: options.backup_retention_enabled,
                retain_last: options.backup_retain_last,
                retain_days: options.backup_retain_days,
                drill_every: options.backup_drill_every,
                drill_max_bytes: options.backup_drill_max_bytes,
            },
        )
        .map_err(|error| std::io::Error::other(error.message))?;
    service.admin = control;
    service
        .webhooks
        .configure(service.admin.directory.clone(), service.clone())?;
    service.publish_reserving()?;
    if let Some(policy) = archive_policy {
        let configure = || -> Result<(), ApiError> {
            let handle = super::backup_policy::Handle::new(&service);
            let observed = handle
                .check_authority(&policy.target, None)?
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::CONFLICT,
                        "archive_policy_invalid",
                        "archive policy requires writer authority",
                    )
                })?;
            let runtime = service
                .admin
                .cloud
                .get()
                .expect("installed archive runtime");
            runtime.seed_installation(&observed.record.installation_id)?;
            runtime.configure(policy, &handle, now_ms() as u64)?;
            // A retained runtime may only have the predecessor's publication.
            // Establish this epoch's encrypted baseline before serving or scheduling.
            if service.archive_before_ack {
                runtime.run_now(&handle)?;
            }
            service.ops.cloud_changed();
            Ok(())
        };
        configure()
            .map_err(|error| std::io::Error::other(format!("{}: {}", error.code, error.message)))?;
    }
    // Recovery mode and in-memory servers have no database file to back up.
    if let Some(runtime) = service.admin.cloud.get()
        && options.database_path.is_some()
    {
        service
            .ops
            .configure_cloud(runtime.clone(), super::backup_policy::Handle::new(&service));
    }
    if let Some(deployments) = &service.tenant_deployments {
        deployments.start_pending(service.admin.audit_log.clone())?;
    }
    Ok((service.clone(), super::routes(service)))
}

pub(super) fn read_memory_bindings(path: &FilePath) -> std::io::Result<super::reserved::Bindings> {
    use std::io::Read;

    let file = std::fs::File::open(path)
        .map_err(|_| std::io::Error::other("memory bindings file is unavailable"))?;
    if !file
        .metadata()
        .map_err(|_| std::io::Error::other("memory bindings file is unavailable"))?
        .is_file()
    {
        return Err(std::io::Error::other(
            "memory bindings source must be a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take((crate::memory::binding::MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| std::io::Error::other("memory bindings file is unavailable"))?;
    let set = crate::memory::binding::parse(&bytes)
        .map_err(|_| std::io::Error::other("memory bindings file is invalid"))?;
    Ok(super::reserved::Bindings::new(set))
}

pub(super) fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
fn invalid(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_input", message)
}

pub fn read_token_file(path: &FilePath, optional: bool) -> std::io::Result<Option<BearerToken>> {
    let mut text = String::new();
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("token source must be a regular file"));
    }
    file.take(259).read_to_string(&mut text)?;
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(&text);
    if optional && text.is_empty() {
        return Ok(None);
    }
    BearerToken::new(text)
        .map(Some)
        .map_err(std::io::Error::other)
}

pub(super) fn routes() -> Router<Service> {
    Router::new()
        .route("/v1/capabilities", get(capabilities))
        .route("/v1/admin/tokens", get(tokens))
        .route("/v1/admin/tokens/reload", post(reload))
        .route(
            "/v1/admin/memory/bindings/reload",
            post(super::memory::reload_bindings),
        )
        .route(
            "/v1/admin/memory/bindings/preflight",
            post(super::memory::preflight_bindings),
        )
        .route(
            "/v1/admin/memory/bindings/status",
            get(super::memory::bindings_status),
        )
        .route("/v1/admin/tokens/revoke-read-only", post(revoke))
        .route("/v1/admin/audit", get(audit))
        .route(
            "/v1/index/hnsw/rebuild",
            get(rebuild_status).post(rebuild_start),
        )
        .route("/v1/index/hnsw/rebuild/poll", post(rebuild_poll))
        .route("/v1/index/hnsw/rebuild/cancel", post(rebuild_cancel))
        .route(
            "/v1/index/hnsw/maintenance",
            get(maintenance_get).put(maintenance_put),
        )
        .route("/v1/index/hnsw/maintenance/tick", post(maintenance_tick))
        .route(
            "/v1/collections/{collection}/index/hnsw/rebuild",
            get(collection_rebuild_status).post(collection_rebuild_start),
        )
        .route(
            "/v1/collections/{collection}/index/hnsw/rebuild/poll",
            post(collection_rebuild_poll),
        )
        .route(
            "/v1/collections/{collection}/index/hnsw/rebuild/cancel",
            post(collection_rebuild_cancel),
        )
        .route(
            "/v1/collections/{collection}/index/hnsw/maintenance",
            get(collection_rebuild_status),
        )
        .route(
            "/v1/collections/{collection}/index/hnsw/maintenance/tick",
            post(collection_maintenance_tick),
        )
        .route("/v1/admin/backups", get(backups).post(backup))
        .route("/v1/admin/restores", post(restore))
        .route("/v1/admin/restores/select", post(select_restore))
}

/// Whether a memory bindings reload can run: a configured file and no gRPC
/// router yet. The capabilities flag `memory_bindings_reload` and the
/// bindings status `reloadable` both answer it.
pub(super) fn reloadable(s: &Service) -> bool {
    s.memory_bindings.source().is_some()
        && s.memory_bindings.is_configured()
        && !s.grpc_built.load(Ordering::SeqCst)
}

async fn capabilities(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    principal: Option<Extension<super::users::Principal>>,
) -> Result<Json<Value>, ApiError> {
    let auth = s.admin.auth.lock().map_err(internal)?;
    let open = auth.admin.is_none();
    let v4 = s.format_version >= 4;
    let backups = s.admin.directory.is_some();
    let scoped = s.admin.credentials.is_some();
    let audit_log = s.admin.audit_log.is_some();
    let mut value = json!({"version":env!("CARGO_PKG_VERSION"),"api_version":1,"role":role.name(),
        "format_version":s.format_version,
        "features":{"read_only":true,"tokens_reload":auth.admin_file.is_some() || auth.read_only_file.is_some(),
        "audit":true,"background_rebuild":true,"maintenance":true,"backup_restore":backups,
        "conditional_writes":true,"filtered_ann":true,
        "collections":v4,"revisions":true,"per_record_etags":true,
        "auto_search":true,"search_auto":true,"hybrid_search":v4,"search_hybrid":v4,"search_explain":true,
        "imports":v4,"quantization":true,"ann_quality":true,"auto_maintenance":true,
        "backup_schedule":backups,"backup_verify":backups,"backup_verify_drill":backups,
        "slow_queries":true,"slow_query_log":true,"prometheus":true,"prometheus_metrics":true,
        "scoped_credentials":scoped,"persistent_audit":audit_log,
        "native_tls":true,"tls_reload":!s.tls.lock().map_err(internal)?.is_empty(),
        "tenants":s.admin.tenants.is_some(),"credential_rate_limits":scoped,"credential_vector_quotas":scoped,"otel":cfg!(feature="otel")},
        "routes":["/health","/ready","/metrics","/openapi.json","/dashboard","/dashboard/app.js","/dashboard/style.css","/dashboard/console-tools.js","/dashboard/observability.js","/dashboard/navigation.js",
        "/v1/admin/tls/reload","/v1/admin/tenants","/v1/admin/tenants/{id}",
        "/v1/capabilities","/v1/database","/v1/vectors","/v1/vectors/{id}","/v1/batches","/v1/search",
        "/v1/index/hnsw","/v1/index/hnsw/quality","/v1/index/hnsw/rebuild","/v1/index/hnsw/rebuild/poll","/v1/index/hnsw/rebuild/cancel",
        "/v1/index/hnsw/maintenance","/v1/index/hnsw/maintenance/tick","/v1/admin/tokens","/v1/admin/tokens/reload",
        "/v1/admin/tokens/revoke-read-only","/v1/admin/audit","/v1/admin/backups","/v1/admin/restores","/v1/admin/restores/select",
        "/v1/collections","/v1/collections/{collection}","/v1/collections/{collection}/settings",
        "/v1/collections/{collection}/vectors","/v1/collections/{collection}/vectors/{id}",
        "/v1/collections/{collection}/batches","/v1/collections/{collection}/search",
        "/v1/collections/{collection}/index/hnsw","/v1/collections/{collection}/index/hnsw/quality",
        "/v1/collections/{collection}/index/hnsw/rebuild","/v1/collections/{collection}/index/hnsw/rebuild/poll",
        "/v1/collections/{collection}/index/hnsw/rebuild/cancel","/v1/collections/{collection}/index/hnsw/maintenance",
        "/v1/collections/{collection}/index/hnsw/maintenance/tick","/v1/collections/{collection}/imports",
        "/v1/imports/{job}","/v1/imports/{job}/chunks/{chunk}","/v1/imports/{job}/finish","/v1/imports/{job}/abort",
        "/v1/admin/maintenance/auto","/v1/admin/maintenance/auto/tick","/v1/admin/backups/schedule",
        "/v1/admin/backups/schedule/run","/v1/admin/backups/{name}/verify","/v1/admin/backups/{name}/drill",
        "/v1/admin/diagnostics/slow-queries","/v1/admin/logs","/v1/admin/metrics/summary","/v1/admin/credentials","/v1/admin/credentials/{id}/rotate",
        "/v1/admin/credentials/{id}/revoke","/v1/admin/audit/persistent"]});
    drop(auth);
    let features = value["features"]
        .as_object_mut()
        .expect("capability features object");
    for (name, enabled) in [
        ("change_feed", v4),
        ("record_expiry", s.format_version >= 5),
        ("kv", s.format_version >= 5),
        ("kv_batch", s.format_version >= 5),
        ("metadata_updates", s.format_version >= 5),
        ("grouped_search", s.format_version >= 5),
        ("recommendations", s.format_version >= 5),
        ("facets", s.format_version >= 5),
        ("numeric_stats", s.format_version >= 5),
        ("geo_search", s.format_version >= 5),
        ("named_vectors", s.format_version >= 5),
        ("sparse_vectors", s.format_version >= 5),
        ("webhooks", v4 && s.admin.directory.is_some()),
        ("disk_ann", s.admin.directory.is_some()),
        ("tenant_lifecycle", s.admin.tenants.is_some()),
        ("accounts", s.admin.users.is_some()),
        ("password_login", s.admin.users.is_some()),
        ("memory_bindings_reload", reloadable(&s)),
        (
            "backup_compaction_preview",
            scoped
                && !open
                && s.serve.mode == super::ServeMode::Standalone
                && s.previews.supported(),
        ),
        ("compaction", s.admin.compaction.get().is_some()),
        ("cloud_backup", s.admin.cloud.get().is_some()),
        // Managed tenant-deployment routes are served (`--tenant-deployments-file`).
        ("tenant_deployments", s.tenant_deployments.is_some()),
    ] {
        features.insert(name.to_owned(), json!(enabled));
    }
    let routes = value["routes"]
        .as_array_mut()
        .expect("capability routes array");
    routes.extend(
        [
            "/v1/changes",
            "/v1/admin/backups/{name}/compaction-preview",
            "/v1/admin/compaction",
            "/v1/admin/compaction/config",
            "/v1/admin/compaction/jobs",
            "/v1/admin/compaction/jobs/{id}",
            "/v1/admin/compaction/jobs/{id}/cancel",
            "/v1/admin/webhooks",
            "/v1/admin/webhooks/{id}",
            "/v1/admin/replication/export",
            "/v1/vectors/{id}/metadata",
            "/v1/collections/{collection}/vectors/{id}/metadata",
            "/v1/collections/{collection}/kv/entry",
            "/v1/collections/{collection}/kv/entries",
            "/v1/collections/{collection}/kv/batch",
            "/v1/collections/{collection}/kv/entries/get",
            "/v1/collections/{collection}/vectors/{id}/named",
            "/v1/collections/{collection}/vectors/configure",
            "/v1/collections/{collection}/search/grouped",
            "/v1/collections/{collection}/recommend",
            "/v1/collections/{collection}/facets",
            "/v1/collections/{collection}/stats/numeric",
            "/v1/collections/{collection}/search/geo",
            "/v1/collections/{collection}/search/named",
            "/v1/collections/{collection}/search/sparse",
            "/v1/collections/{collection}/search/dense-sparse",
            "/v1/collections/{collection}/query",
            "/v1/collections/{collection}/index/disk-ann",
            "/v1/collections/{collection}/search/disk-ann",
            "/v1/admin/tenants/{id}/usage",
            "/v1/admin/tenants/{id}/settings",
            "/v1/admin/tenants/{id}/suspend",
            "/v1/admin/tenants/{id}/resume",
            "/v1/auth/config",
            "/v1/auth/login",
            "/v1/auth/session",
            "/v1/auth/logout",
            "/v1/auth/password",
            "/v1/admin/users",
            "/v1/admin/users/{id}",
            "/v1/admin/users/{id}/password",
            "/v1/admin/memory/bindings/reload",
            "/v1/admin/memory/bindings/preflight",
            "/v1/admin/memory/bindings/status",
            "/v1/admin/cloud-backup",
            "/v1/admin/cloud-backup/run",
            "/v1/admin/cloud-backup/collect",
            "/v1/admin/cloud-backup/sets",
            "/v1/admin/cloud-backup/sets/{id}/drill",
            "/v1/admin/cloud-backup/sets/{id}/restore",
            "/v1/admin/cloud-backup/sets/{id}/pins",
            "/v1/admin/cloud-backup/sets/{id}/pins/{pin}",
        ]
        .into_iter()
        .map(|route| json!(route)),
    );
    if let Role::Scoped(grant) = &role {
        value["scope"] = grant.json();
    }
    if !open
        && matches!(role, Role::Admin)
        && s.admin.tenants.is_some()
        && let Some(deployments) = &s.tenant_deployments
    {
        let actor = super::audit::actor(&role, principal.as_ref().map(|p| &p.0));
        let profiles = deployments.dedicated_profiles(&actor);
        if !profiles.is_empty() {
            value["dedicated_aca_profiles"] = Value::Array(profiles);
        }
    }
    value["identity"] = identity(&s, &role, open, principal.as_ref().map(|p| &p.0));
    Ok(Json(value))
}
/// Who the presented token is, for display only. Authorization still comes
/// from `role` and `scope`; labels never contain secrets.
fn identity(s: &Service, role: &Role, open: bool, user: Option<&super::users::Principal>) -> Value {
    // A trusted backend has no tenant store; its fresh control state names
    // the tenant (display only, so a stale view just omits the name).
    let tenant_name = |id: &Option<String>| {
        let id = id.as_ref()?;
        match (&s.trust, &s.admin.tenants) {
            (Some(trust), _) => trust.tenant_quota(id).ok().flatten().map(|t| t.name),
            (None, Some(tenants)) => tenants.name(id),
            (None, None) => None,
        }
    };
    // A signed-in dashboard user, direct or (OD-004) forwarded by a gateway.
    let user_json = |user_id: Option<&str>,
                     username: &str,
                     account_role: super::users::AccountRole,
                     tenant_id: &Option<String>,
                     must_change_password: bool| {
        let tenant = tenant_name(tenant_id);
        let mut label = username.to_owned();
        if let Some(id) = tenant_id {
            label.push_str(&format!(" · {}", tenant.as_deref().unwrap_or(id)));
        }
        label.push_str(&format!(" · {}", account_role.label()));
        json!({"kind":"user","label":label,"user_id":user_id,
            "username":username,"account_role":account_role.name(),
            "tenant_id":tenant_id,"tenant_name":tenant,
            "must_change_password":must_change_password})
    };
    if let Some(user) = user {
        return user_json(
            Some(&user.user_id),
            &user.username,
            user.role,
            &user.tenant_id,
            user.must_change_password,
        );
    }
    match role {
        Role::Admin if open => json!({"kind":"open",
            "label":"Open access (no admin token configured; every caller is admin)"}),
        Role::Admin => json!({"kind":"super_admin","label":"Super admin (bootstrap admin token)"}),
        Role::ReadOnly => json!({"kind":"read_only","label":"Read-only token"}),
        // OD-004: a dashboard user a gateway signed in, forwarded to a
        // trusted backend as a session grant.
        Role::Scoped(grant)
            if !grant.api_credential
                && super::credentials::user_account_id(&grant.id).is_some() =>
        {
            let account_role = if grant.allows(super::credentials::Op::Write) {
                super::users::AccountRole::Editor
            } else {
                super::users::AccountRole::Viewer
            };
            user_json(
                super::credentials::user_account_id(&grant.id),
                &grant.name,
                account_role,
                &grant.tenant_id,
                false,
            )
        }
        Role::Scoped(grant) => {
            let tenant_name = tenant_name(&grant.tenant_id);
            let mut label = format!("API key \"{}\" ({})", grant.name, grant.id);
            if let Some(id) = &grant.tenant_id {
                label.push_str(&format!(
                    " · tenant \"{}\"",
                    tenant_name.as_deref().unwrap_or(id)
                ));
            }
            json!({"kind":"scoped","label":label,"credential_id":grant.id,
                "credential_name":grant.name,"tenant_id":grant.tenant_id,"tenant_name":tenant_name})
        }
    }
}
#[cfg(test)]
mod token_revocation_tests;

pub(super) const TOKEN_REVOCATIONS: &str = "read-only-token-revocations.json";

fn token_fingerprint(token: &BearerToken) -> String {
    let length = token.0.iter().position(|byte| *byte == 0).unwrap_or(256);
    hex(&Sha256::digest(&token.0[..length]))
}

fn read_token_revocations(directory: &FilePath) -> std::io::Result<Vec<String>> {
    let read = || {
        let path = directory.join(TOKEN_REVOCATIONS);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(std::io::Error::other("expected a regular file"));
            }
            Ok(_) => {}
        }
        let fingerprints: Vec<String> = serde_json::from_slice(&std::fs::read(path)?)
            .map_err(|_| std::io::Error::other("invalid fingerprint list"))?;
        if fingerprints.is_empty()
            || fingerprints.iter().any(|fingerprint| {
                fingerprint.len() != 64
                    || !fingerprint
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        {
            return Err(std::io::Error::other("invalid SHA-256 fingerprint"));
        }
        Ok(fingerprints)
    };
    read().map_err(|error| {
        std::io::Error::new(
            error.kind(),
            format!("read-only token revocation marker: {error}"),
        )
    })
}

impl Auth {
    fn load(options: &ServerOptions, directory: Option<&FilePath>) -> std::io::Result<Self> {
        let mut auth = Self {
            admin: options.admin_token.clone(),
            read_only: options.read_only_token.clone(),
            admin_file: options.admin_token_file.clone(),
            read_only_file: options.read_only_token_file.clone(),
            generation: 1,
            ..Self::default()
        };
        auth.refresh_revocations(directory)?;
        auth.reject_revoked();
        Ok(auth)
    }

    fn refresh_revocations(&mut self, directory: Option<&FilePath>) -> std::io::Result<()> {
        if let Some(directory) = directory {
            self.revoked_fingerprints
                .extend(read_token_revocations(directory)?);
            self.revoked_fingerprints.sort_unstable();
            self.revoked_fingerprints.dedup();
        }
        Ok(())
    }

    fn reject_revoked(&mut self) {
        if let Some(token) = &self.read_only {
            self.read_only_revoked = self
                .revoked_fingerprints
                .contains(&token_fingerprint(token));
            if self.read_only_revoked {
                self.read_only = None;
            }
        }
    }
}

fn token_status(a: &Auth) -> Value {
    json!({"generation":a.generation,"admin_file_configured":a.admin_file.is_some(),
        "read_only_configured":a.read_only.is_some(),"read_only_file_configured":a.read_only_file.is_some(),
        "read_only_revoked":a.read_only_revoked})
}
async fn tokens(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let auth = s.admin.auth.lock().map_err(internal)?;
    Ok(Json(token_status(&auth)))
}
async fn reload(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let state = s.admin.clone();
    tokio::task::spawn_blocking(move || {
        let snapshot = state.auth.lock().map_err(internal)?.clone();
        let a = &snapshot;
        if a.admin_file.is_none() && a.read_only_file.is_none() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "no_token_files",
                "no configured token files",
            ));
        }
        let admin = match &a.admin_file {
            Some(p) => read_token_file(p, false)
                .map_err(|_| invalid("admin token file unavailable or invalid"))?,
            None => a.admin.clone(),
        };
        let read_only = match &a.read_only_file {
            Some(p) => read_token_file(p, true)
                .map_err(|_| invalid("read-only token file unavailable or invalid"))?,
            None => a.read_only.clone(),
        };
        if let (Some(admin), Some(read_only)) = (&admin, &read_only)
            && bool::from(admin.0.ct_eq(&read_only.0))
        {
            return Err(invalid("admin and read-only tokens must differ"));
        }
        let mut updated = snapshot.clone();
        updated
            .refresh_revocations(state.directory.as_deref())
            .map_err(internal)?;
        updated.admin = admin;
        updated.read_only = read_only;
        if updated.read_only_file.is_some() {
            updated.read_only_revoked = false;
        }
        updated.reject_revoked();
        let mut a = state.auth.lock().map_err(internal)?;
        if a.generation != snapshot.generation {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "tokens_changed",
                "credentials changed during reload; inspect status before retrying",
            ));
        }
        updated.generation += 1;
        *a = updated;
        Ok(Json(token_status(&a)))
    })
    .await
    .map_err(internal)?
}
async fn revoke(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let mut a = s.admin.auth.lock().map_err(internal)?;
        let mut updated = a.clone();
        updated
            .refresh_revocations(s.admin.directory.as_deref())
            .map_err(internal)?;
        if let Some(token) = &updated.read_only {
            let fingerprint = token_fingerprint(token);
            if !updated.revoked_fingerprints.contains(&fingerprint) {
                updated.revoked_fingerprints.push(fingerprint);
            }
            updated.read_only_revoked = true;
        }
        if let Some(directory) = &s.admin.directory
            && !updated.revoked_fingerprints.is_empty()
        {
            let bytes = serde_json::to_vec(&updated.revoked_fingerprints).map_err(internal)?;
            let mut file = tempfile::NamedTempFile::new_in(directory).map_err(internal)?;
            file.write_all(&bytes).map_err(internal)?;
            file.as_file().sync_all().map_err(internal)?;
            file.persist(directory.join(TOKEN_REVOCATIONS)).map_err(internal)?;
            sync_directory(directory)?;
        }
        updated.read_only = None;
        updated.generation += 1;
        *a = updated;
        let mut status = token_status(&a);
        if s.admin.directory.is_none() {
            status["note"] = json!(
                "Revocation is runtime-only without an admin directory; a restart may reload the token."
            );
        }
        Ok(Json(status))
    })
    .await
    .map_err(internal)?
}
async fn audit(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({"items":s.admin.audit.lock().map_err(internal)?.iter().cloned().collect::<Vec<_>>(),"capacity":256}),
    ))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct IndexConfig {
    m: usize,
    ef_construction: usize,
    #[serde(deserialize_with = "seed")]
    seed: u64,
}
pub(super) fn seed<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Seed {
        Number(u64),
        Text(String),
    }
    match Seed::deserialize(deserializer)? {
        Seed::Number(n) => Ok(n),
        Seed::Text(s) => super::id(&s)
            .map_err(|_| serde::de::Error::custom("seed must be a canonical decimal u64")),
    }
}
impl Default for IndexConfig {
    fn default() -> Self {
        let c = crate::HnswConfig::default();
        Self {
            m: c.m,
            ef_construction: c.ef_construction,
            seed: c.seed,
        }
    }
}
impl IndexConfig {
    pub(super) fn validated(self) -> Result<crate::HnswConfig, ApiError> {
        let c = crate::HnswConfig {
            m: self.m,
            ef_construction: self.ef_construction,
            seed: self.seed,
        };
        c.validate()?;
        Ok(c)
    }
    fn json(self) -> Value {
        json!({"m":self.m,"ef_construction":self.ef_construction,"seed":self.seed.to_string()})
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Limits {
    max_records: usize,
    max_snapshot_vector_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        let l = crate::HnswRebuildLimits::default();
        Self {
            max_records: l.max_records,
            max_snapshot_vector_bytes: l.max_snapshot_vector_bytes,
        }
    }
}
impl Limits {
    pub(super) fn core(self) -> crate::HnswRebuildLimits {
        crate::HnswRebuildLimits {
            max_records: self.max_records,
            max_snapshot_vector_bytes: self.max_snapshot_vector_bytes,
        }
    }
    pub(super) fn json(self) -> Value {
        json!({"max_records":self.max_records,"max_snapshot_vector_bytes":self.max_snapshot_vector_bytes})
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Maintenance {
    config: IndexConfig,
    metric: crate::DistanceMetric,
    limits: Limits,
    rebuild_at_buffered_ids: usize,
    rebuild_at_buffer_vector_bytes: usize,
}
impl Default for Maintenance {
    fn default() -> Self {
        let p = crate::HnswMaintenancePolicy::default();
        Self {
            config: IndexConfig::default(),
            metric: crate::DistanceMetric::default(),
            limits: Limits::default(),
            rebuild_at_buffered_ids: p.rebuild_at_buffered_ids,
            rebuild_at_buffer_vector_bytes: p.rebuild_at_buffer_vector_bytes,
        }
    }
}
impl Maintenance {
    fn policy(self) -> crate::HnswMaintenancePolicy {
        crate::HnswMaintenancePolicy {
            rebuild_at_buffered_ids: self.rebuild_at_buffered_ids,
            rebuild_at_buffer_vector_bytes: self.rebuild_at_buffer_vector_bytes,
            limits: self.limits.core(),
        }
    }
    fn json(self) -> Value {
        json!({"config":self.config.json(),"metric":self.metric,"limits":self.limits.json(),
        "rebuild_at_buffered_ids":self.rebuild_at_buffered_ids,"rebuild_at_buffer_vector_bytes":self.rebuild_at_buffer_vector_bytes})
    }
}
pub(super) fn outcome(s: crate::HnswRebuildStatus) -> &'static str {
    use crate::HnswRebuildStatus::*;
    match s {
        Idle => "idle",
        Running => "running",
        Cancelling => "cancelling",
        Published => "published",
        Cancelled => "cancelled",
        Superseded => "superseded",
        CatchUpOverflow => "catch_up_overflow",
    }
}
fn capacity(c: crate::HnswBufferCapacity) -> Value {
    json!({"buffered_ids":c.buffered_ids,"buffer_vector_bytes":c.buffer_vector_bytes,"remaining_ids":c.remaining_ids,"remaining_vector_bytes":c.remaining_vector_bytes})
}
fn status(s: crate::HnswMaintenanceStatus) -> Value {
    use crate::HnswPressure::*;
    json!({"ready":s.ready,"pressure":match s.pressure {Healthy=>"healthy",RebuildRecommended=>"rebuild_recommended",CapacityExhausted=>"capacity_exhausted",Unavailable=>"unavailable",CatchUpOverflow=>"catch_up_overflow"},
        "active_buffer":s.active_buffer.map(capacity),"rebuild":s.rebuild.map(|p| json!({
            "config":{"m":p.config.m,"ef_construction":p.config.ef_construction,"seed":p.config.seed.to_string()},
            "metric":p.metric,"snapshot_records":p.snapshot_records,"processed_records":p.processed_records,
            "worker_finished":p.worker_finished,"phase":p.phase,"terminal_reason":p.terminal_reason.map(outcome),
            "catchup_buffer":p.catchup_buffer.map(capacity)}))})
}
fn current(s: &Service) -> Result<Maintenance, ApiError> {
    s.admin.maintenance.lock().map(|p| *p).map_err(internal)
}
async fn maintenance_get(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let p = current(&s)?;
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        Ok(Json(json!({"policy":p.json(),"status":status(db.hnsw_maintenance_status(p.config.validated()?,p.metric,p.policy())?)})))
    }).await
}
async fn maintenance_put(
    State(s): State<Service>,
    input: Result<Json<Maintenance>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let p = body(input)?;
    let admin = s.admin.clone();
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        let result = db.hnsw_maintenance_status(p.config.validated()?, p.metric, p.policy())?;
        *admin.maintenance.lock().map_err(internal)? = p;
        Ok(Json(json!({"policy":p.json(),"status":status(result)})))
    })
    .await
}
async fn maintenance_tick(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let p = current(&s)?;
    let metrics = s.metrics.clone();
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        let r = db.maintain_hnsw(p.config.validated()?, p.metric, p.policy())?;
        if r.started {
            metrics.background_started.fetch_add(1, Ordering::Relaxed);
        }
        if r.outcome == crate::HnswRebuildStatus::Published {
            metrics.background_published.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Json(
            json!({"outcome":outcome(r.outcome),"started":r.started,"status":status(r.status)}),
        ))
    })
    .await
}
async fn rebuild_status(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    maintenance_get(State(s)).await
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Start {
    config: IndexConfig,
    metric: crate::DistanceMetric,
    limits: Limits,
}
async fn rebuild_start(
    State(s): State<Service>,
    input: Result<Json<Start>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let p = body(input)?;
    let metrics = s.metrics.clone();
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        db.start_hnsw_rebuild(p.config.validated()?, p.metric, p.limits.core())?;
        metrics.background_started.fetch_add(1, Ordering::Relaxed);
        Ok((StatusCode::ACCEPTED, Json(json!({"outcome":"running"}))))
    })
    .await
}
async fn rebuild_poll(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let metrics = s.metrics.clone();
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        let status = db.poll_hnsw_rebuild()?;
        if status == crate::HnswRebuildStatus::Published {
            metrics.background_published.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Json(json!({"outcome":outcome(status)})))
    })
    .await
}
async fn rebuild_cancel(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let scope = s.scope(Role::Admin);
    s.run(move |db| {
        scope.collection(db, &Target::Legacy)?;
        db.ensure_healthy()?;
        Ok(Json(json!({"cancelled":db.cancel_hnsw_rebuild()})))
    })
    .await
}

/// Collection rebuild body: identity overrides (defaults: collection settings)
/// plus snapshot limits.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CollectionStart {
    metric: Option<crate::DistanceMetric>,
    config: Option<IndexConfig>,
    quantization: Option<super::collections::QuantizationName>,
    rerank_multiplier: Option<u8>,
    limits: Limits,
}

fn identity_json(
    metric: crate::DistanceMetric,
    config: crate::HnswConfig,
    options: crate::AnnOptions,
) -> Value {
    json!({"metric":metric,
        "config":{"m":config.m,"ef_construction":config.ef_construction,"seed":config.seed.to_string()},
        "quantization":super::quantization_name(options.quantization),
        "rerank_multiplier":options.rerank_multiplier})
}

async fn collection_rebuild_status(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    target: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, ApiError> {
    let target = super::collection_path(target)?;
    let p = current(&s)?;
    let scope = s.scope(role);
    s.run(move |db| {
        let id = scope.collection(db, &target)?.id();
        let (metric, config, options) = super::identity(db, id, &target);
        let report =
            db.maintenance_status_with_options_in(id, config, metric, options, p.policy())?;
        Ok(Json(
            json!({"identity":identity_json(metric, config, options),
            "policy":{"limits":p.limits.json(),"rebuild_at_buffered_ids":p.rebuild_at_buffered_ids,
                "rebuild_at_buffer_vector_bytes":p.rebuild_at_buffer_vector_bytes},
            "status":status(report)}),
        ))
    })
    .await
}

async fn collection_rebuild_start(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    target: Result<Path<String>, PathRejection>,
    input: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let target = super::collection_path(target)?;
    let input: CollectionStart = super::optional(&input)?;
    let metrics = s.metrics.clone();
    let scope = s.scope(role);
    s.run(move |db| {
        let id = scope.collection(db, &target)?.id();
        let identity = super::IdentityInput {
            metric: input.metric,
            config: input.config,
            quantization: input.quantization,
            rerank_multiplier: input.rerank_multiplier,
        };
        let (metric, config, options) = identity.resolve(db, id, &target)?;
        db.start_rebuild_with_options_in(id, config, metric, options, input.limits.core())?;
        metrics.background_started.fetch_add(1, Ordering::Relaxed);
        Ok((StatusCode::ACCEPTED, Json(json!({"outcome":"running"}))))
    })
    .await
}

async fn collection_rebuild_poll(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    target: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, ApiError> {
    let target = super::collection_path(target)?;
    let metrics = s.metrics.clone();
    let scope = s.scope(role);
    s.run(move |db| {
        let id = scope.collection(db, &target)?.id();
        let status = db.poll_rebuild_in(id)?;
        if status == crate::HnswRebuildStatus::Published {
            metrics.background_published.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Json(json!({"outcome":outcome(status)})))
    })
    .await
}

async fn collection_rebuild_cancel(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    target: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, ApiError> {
    let target = super::collection_path(target)?;
    let scope = s.scope(role);
    s.run(move |db| {
        let id = scope.collection(db, &target)?.id();
        Ok(Json(json!({"cancelled":db.cancel_rebuild_in(id)})))
    })
    .await
}

async fn collection_maintenance_tick(
    State(s): State<Service>,
    Extension(role): Extension<Role>,
    target: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, ApiError> {
    let target = super::collection_path(target)?;
    let p = current(&s)?;
    let metrics = s.metrics.clone();
    let scope = s.scope(role);
    s.run(move |db| {
        let id = scope.collection(db, &target)?.id();
        let (metric, config, options) = super::identity(db, id, &target);
        let r = db.maintain_with_options_in(id, config, metric, options, p.policy())?;
        if r.started {
            metrics.background_started.fetch_add(1, Ordering::Relaxed);
        }
        if r.outcome == crate::HnswRebuildStatus::Published {
            metrics.background_published.fetch_add(1, Ordering::Relaxed);
        }
        Ok(Json(
            json!({"outcome":outcome(r.outcome),"started":r.started,"status":status(r.status)}),
        ))
    })
    .await
}

pub(super) fn generated(name: &str, prefix: &str) -> bool {
    name.starts_with(prefix)
        && name.ends_with(".vlite")
        && name.len() <= 96
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !name.contains("..")
}
fn directory(s: &Service) -> Result<PathBuf, ApiError> {
    s.admin.directory.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "admin_directory_disabled",
            "configure VLITE_ADMIN_DIR to enable backups",
        )
    })
}
pub(super) fn safe_file(dir: &FilePath, name: &str, prefix: &str) -> Result<PathBuf, ApiError> {
    if !generated(name, prefix) {
        return Err(invalid("invalid generated snapshot name"));
    }
    let p = dir.join(name);
    let m = std::fs::symlink_metadata(&p).map_err(|_| invalid("snapshot not found"))?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(invalid("snapshot must be a regular file"));
    }
    Ok(p)
}
fn inspection(i: crate::maintenance::Inspection) -> Value {
    json!({"format_version":i.format_version,"dimensions":i.dimensions,"live_records":i.live_records,
        "file_bytes":i.file_bytes,"valid_bytes":i.valid_bytes,"incomplete_tail_bytes":i.incomplete_tail_bytes})
}
static NAMES: AtomicU64 = AtomicU64::new(0);
pub(super) fn name(prefix: &str) -> String {
    format!(
        "{prefix}{}-{}-{}.vlite",
        now_ms(),
        std::process::id(),
        NAMES.fetch_add(1, Ordering::Relaxed)
    )
}
async fn backups(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let Some(dir) = s.admin.directory.clone() else {
        return Ok(Json(
            json!({"enabled":false,"items":[],"restart_required":true}),
        ));
    };
    s.run(move |_| {
        let mut items = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(internal)? {
            let entry = entry.map_err(internal)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = if generated(&name, "backup-") {
                "backup"
            } else if generated(&name, "restore-") {
                "restore"
            } else {
                continue;
            };
            if !entry.file_type().map_err(internal)?.is_file() {
                continue;
            }
            let manifest = if kind == "backup" {
                super::ops::read_manifest(&dir, &name)
            } else {
                None
            };
            items.push(
                json!({"name":name,"kind":kind,"bytes":entry.metadata().map_err(internal)?.len(),"manifest":manifest}),
            );
            if items.len() == 1000 {
                break;
            }
        }
        Ok(Json(
            json!({"enabled":true,"items":items,"restart_required":true}),
        ))
    })
    .await
}
async fn backup(State(s): State<Service>) -> Result<(StatusCode, Json<Value>), ApiError> {
    let dir = directory(&s)?;
    let ops = s.ops.clone();
    s.run(move |db| {
        let (name, staged) = super::ops::snapshot(db, &dir)?;
        let (report, manifest) = super::ops::publish(&dir, staged, &name)?;
        ops.audit(json!({"event":"backup_created","name":name,"bytes":manifest["bytes"]}));
        Ok((
            StatusCode::CREATED,
            Json(json!({"name":name,"inspection":inspection(report),"manifest":manifest,"restart_required":true})),
        ))
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
    backup: String,
    sequence: Option<u64>,
    timestamp_ms: Option<u64>,
}
async fn restore(
    State(s): State<Service>,
    input: Result<Json<Restore>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let input = body(input)?;
    if input.sequence.is_some() && input.timestamp_ms.is_some() {
        return Err(invalid("sequence and timestamp_ms are mutually exclusive"));
    }
    let dir = directory(&s)?;
    let encryption_key = s.encryption_key.clone();
    s.run(move |_| {
        let source = safe_file(&dir, &input.backup, "backup-")?;
        let name = name("restore-");
        let destination = dir.join(&name);
        let report = match (input.sequence, input.timestamp_ms) {
            (Some(sequence), None) => {
                crate::maintenance::restore_to(
                    None,
                    &source,
                    &destination,
                    crate::maintenance::RestoreTarget::Sequence(sequence),
                    encryption_key.as_ref(),
                )?
                .output
            }
            (None, Some(timestamp)) => {
                crate::maintenance::restore_to(
                    None,
                    &source,
                    &destination,
                    crate::maintenance::RestoreTarget::TimestampMs(timestamp),
                    encryption_key.as_ref(),
                )?
                .output
            }
            (None, None) => match encryption_key.as_ref() {
                Some(key) => crate::maintenance::restore_with_key(source, destination, key)?,
                None => crate::maintenance::restore(source, destination)?,
            },
            (Some(_), Some(_)) => unreachable!(),
        };
        Ok((
            StatusCode::CREATED,
            Json(json!({"name":name,"inspection":inspection(report),"restart_required":true})),
        ))
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Select {
    name: String,
}
pub(super) fn sync_directory(dir: &FilePath) -> Result<(), ApiError> {
    #[cfg(unix)]
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(internal)?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
async fn select_restore(
    State(s): State<Service>,
    input: Result<Json<Select>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let input = body(input)?;
    let dir = directory(&s)?;
    let pins = s.admin.compaction.get().cloned();
    s.run(move |_| {
        // Serialized with compaction selection: refused while a compaction job
        // is active or a committed compaction authority pins the selection.
        let _guard = super::compaction::selection_guard(pins.as_deref(), &dir)?;
        let path = safe_file(&dir, &input.name, "restore-")?;
        let report = crate::maintenance::inspect(path)?;
        if report.incomplete_tail_bytes != 0 {
            return Err(invalid("restore has incomplete tail"));
        }
        let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(internal)?;
        file.write_all(input.name.as_bytes()).map_err(internal)?;
        file.as_file().sync_all().map_err(internal)?;
        file.persist(dir.join("next-startup")).map_err(internal)?;
        sync_directory(&dir)?;
        Ok(Json(
            json!({"name":input.name,"restart_required":true,"inspection":inspection(report)}),
        ))
    })
    .await
}
/// Resolves only a validated generated restored copy. A selection remains active
/// across restarts until the operator removes the private marker offline.
pub fn selected_database(directory: &FilePath) -> std::io::Result<Option<PathBuf>> {
    StartupSelection::resolve(directory)?
        .map(StartupSelection::validated_path)
        .transpose()
}

/// Keep the path private until inspection or a validated writer open succeeds.
pub struct StartupSelection {
    path: PathBuf,
    from_marker: bool,
}

impl StartupSelection {
    pub fn resolve(directory: &FilePath) -> std::io::Result<Option<Self>> {
        // Compaction authority takes precedence and verifies the candidate lineage.
        if let Some(path) = super::compaction::selected(directory)? {
            return Ok(Some(Self {
                path,
                from_marker: false,
            }));
        }
        let marker = directory.join("next-startup");
        let metadata = match std::fs::symlink_metadata(&marker) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if !metadata.is_file() {
            return Err(std::io::Error::other(
                "startup marker must be a regular file",
            ));
        }
        let file = super::ops::open_unfollowed(&marker)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::other("startup marker changed during open"));
        }
        let mut name = String::new();
        file.take(97).read_to_string(&mut name)?;
        let path = safe_file(directory, &name, "restore-")
            .map_err(|_| std::io::Error::other("invalid startup selection"))?;
        Ok(Some(Self {
            path,
            from_marker: true,
        }))
    }

    fn validated_path(self) -> std::io::Result<PathBuf> {
        if self.from_marker {
            let report = crate::maintenance::inspect(&self.path)
                .map_err(|_| std::io::Error::other("startup selection failed validation"))?;
            if report.incomplete_tail_bytes != 0 {
                return Err(std::io::Error::other(
                    "startup selection has incomplete tail",
                ));
            }
        }
        Ok(self.path)
    }

    pub fn open(self, key: Option<&crate::EncryptionKey>) -> crate::Result<(Database, PathBuf)> {
        if let Some(key) = key {
            // Keep the existing selection restrictions for keyed starts.
            let path = self.validated_path()?;
            return Ok((Database::open_encrypted(&path, key)?, path));
        }
        // Open validates every frame and rejects incomplete tails under the
        // writer lock. Inspecting first would replay the entire restore twice.
        let db = Database::open(&self.path)?;
        Ok((db, self.path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[test]
    fn marker_resolution_defers_replay_until_exclusive_open() {
        let dir = tempfile::tempdir().unwrap();
        let name = "restore-startup.vlite";
        let path = dir.path().join(name);
        let mut owner = Database::create(&path, 1).unwrap();
        std::fs::write(dir.path().join("next-startup"), name).unwrap();

        // Inspection needs the file lock, but resolving the marker must not.
        assert!(selected_database(dir.path()).is_err());
        let selected = StartupSelection::resolve(dir.path()).unwrap().unwrap();
        owner.put(1, &[1.0], b"last write").unwrap();
        owner.close().unwrap();

        let (db, opened) = selected.open(None).unwrap();
        assert_eq!(opened, path);
        assert_eq!(db.len(), 1);
        assert!(matches!(Database::open(&path), Err(Error::Locked)));
    }

    #[test]
    fn a_key_does_not_make_an_encrypted_file_a_valid_restore_marker_target() {
        let dir = tempfile::tempdir().unwrap();
        let name = "restore-encrypted.vlite";
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        Database::create_with_options(
            dir.path().join(name),
            1,
            crate::CreateOptions {
                encryption: Some(key.clone()),
                ..Default::default()
            },
        )
        .unwrap()
        .close()
        .unwrap();
        std::fs::write(dir.path().join("next-startup"), name).unwrap();

        assert!(selected_database(dir.path()).is_err());
        let selected = StartupSelection::resolve(dir.path()).unwrap().unwrap();
        assert!(selected.open(Some(&key)).is_err());
    }

    fn poison<T>(mutex: &Mutex<T>) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = mutex.lock().unwrap();
            panic!("injected mutex poison");
        }));
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn poisoned_admin_locks_return_internal_errors_without_panicking_or_bypassing_auth() {
        let directory = tempfile::tempdir().unwrap();
        let service = Service::new(Database::create(directory.path().join("db"), 1).unwrap());
        poison(&service.admin.audit);
        service.admin.record(json!({"event":"must_log_failure"}));
        assert_eq!(
            audit(State(service.clone())).await.unwrap_err().status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        poison(&service.admin.maintenance);
        assert_eq!(
            maintenance_get(State(service.clone()))
                .await
                .unwrap_err()
                .status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            maintenance_tick(State(service.clone()))
                .await
                .unwrap_err()
                .status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        poison(&service.admin.auth);
        assert_eq!(
            capabilities(State(service.clone()), Extension(Role::Admin), None)
                .await
                .unwrap_err()
                .status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            tokens(State(service.clone())).await.unwrap_err().status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            revoke(State(service.clone())).await.unwrap_err().status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        let app = super::super::configured_routes(service);
        for (path, expected) in [
            ("/v1/database", StatusCode::INTERNAL_SERVER_ERROR),
            ("/v1/capabilities", StatusCode::INTERNAL_SERVER_ERROR),
            ("/health", StatusCode::OK),
        ] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
            assert_eq!(response.headers()["cache-control"], "no-store");
            assert!(response.headers().contains_key("x-request-id"));
        }
    }
}
