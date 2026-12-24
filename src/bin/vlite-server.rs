use std::{
    error::Error,
    ffi::{OsStr, OsString},
    net::SocketAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::net::TcpListener;
use vlite::{
    AnnSnapshotLoad, Database, Durability, FormatVersion,
    server::{
        BearerToken, CloudRestore, GatewayTrust, GatewayTrustConfig, GroupCommitConfig, Managed,
        ManagedHandle, ReaderApply, ReaderApplyConfig, RecoveryError, RestoreMode, ServeMode,
        ServerOptions, Service, TenantDeploymentsConfig, WriterAuthority, configure_then_bind,
        configured_admin_router, read_token_file, secret_projection::SecretProjection,
        selected_database,
    },
};

const USAGE: &str = "usage: vlite-server <database-path> [--providers-file <path> | VLITE_PROVIDERS_FILE] [--memory-bindings-file <path> | VLITE_MEMORY_BINDINGS_FILE] [--create-if-missing <dimensions> [--create-format 3|4|5]] (default 5: graph-enabled; 3 and 4 create plain vector files) [--bind <ip:port>] [--tls-cert <pem> --tls-key <pem>] [--otlp-endpoint <url>] [--grpc-bind <ip:port> [--grpc-tls-cert <pem> --grpc-tls-key <pem> [--grpc-tls-client-ca <pem>]]] [--allow-remote] [--ann-snapshot] [--lock-held-reads] [--group-commit [--group-commit-requests <1..16>] [--group-commit-bytes <1024..268435456>] [--group-commit-delay-ms <0..100>]] [--durability periodic|full|none] (default periodic) [--flush-interval-ms <1..60000>] (periodic only, default 60000; none keeps the database in memory only, needs --create-if-missing and loses all data when the server stops) [--encryption-key-file <path> | VLITE_ENCRYPTION_KEY | VLITE_ENCRYPTION_KEY_HEX] [--token-file <path> | --insecure-local]; admin: VLITE_AUTH_TOKEN or VLITE_AUTH_TOKEN_FILE; optional read-only: VLITE_READ_ONLY_TOKEN or VLITE_READ_ONLY_TOKEN_FILE; backups/credentials/persistent audit: VLITE_ADMIN_DIR; off-by-default schedules: VLITE_AUTO_MAINTENANCE_INTERVAL_SECS, VLITE_BACKUP_INTERVAL_SECS, VLITE_BACKUP_RETENTION_ENABLED=1, VLITE_BACKUP_RETAIN_LAST, VLITE_BACKUP_RETAIN_DAYS, VLITE_BACKUP_DRILL_EVERY, VLITE_BACKUP_DRILL_MAX_BYTES; VLITE_SLOW_QUERY_MS; VLITE_METRICS_WITH_MEMORY=1 (serve /metrics and the metrics summary while agent memory is configured; their totals then include memory data); dashboard sign-in (needs VLITE_ADMIN_DIR and an admin token): VLITE_TRUSTED_PROXY=1 behind a proxy that sets X-Forwarded-Proto/For, VLITE_SESSION_IDLE_MINUTES (default 30), VLITE_SESSION_MAX_HOURS (default 8), optional first super admin: VLITE_ADMIN_USERNAME with VLITE_ADMIN_PASSWORD_FILE; [--log-buffer <n>] (default 2000, maximum 100000); [--serve-mode standalone|writer|reader | VLITE_SERVE_MODE] (default standalone; reader serves an existing file read-only and refuses writes, creation, durability, group commit, ANN snapshots, gRPC and VLITE_ADMIN_DIR); [--reader-apply-file <json>] (reader mode only, no environment variable; JSON requires target_file, follower_dir, capacity_bytes (1..1073741824, 1 GiB cap), staleness_bound_ms (1..3600000), poll_interval_ms (positive and below the staleness bound); optional shared_key_file and isolated_pins (default false; pins with reader pin objects instead of set record writes); two private follower slots <follower_dir>/reader-a|reader-b; positional path must be <follower_dir>/reader-a/database.vlite; an encrypted HA archive needs the database key from --encryption-key-file, VLITE_ENCRYPTION_KEY or VLITE_ENCRYPTION_KEY_HEX, and a key with a plaintext archive is refused); opt-in Azure Blob cloud backup policy: PUT /v1/admin/cloud-backup (emulator shared key: VLITE_CLOUD_BACKUP_SHARED_KEY_FILE); offline isolated cloud restore: vlite-server cloud-sets | cloud-restore (run either without arguments for its usage); [--gateway-trust-file <json>] (feature-aca-ha gateway-trusted backend: data requests are authorized only by gateway-signed principal envelopes checked against the shared control state; refuses --insecure-local, --grpc-bind, --durability none and VLITE_ADMIN_DIR); DB-free gateway: vlite-server gateway --config <json> [--require-reader-only-qualification] (synthetic launch-ledger-observed runs only: --require-gateway-config-pin directly after it requires VLITE_GATEWAY_CONFIG_SHA256, the lowercase hex SHA-256 of the exact configuration file bytes, which the gateway refuses without that flag); its keys: vlite-server gateway-keygen; its shared control state: vlite-server control-state publish|update (run either without arguments for its usage; a database literally named gateway, gateway-keygen, control-state, failover, authority or tenant-deployment needs a ./ prefix); \
managed tenant deployments: vlite-server tenant-deployment create|readers|migrate|retire|status|resume|cancel|... (run without a verb for usage; work and deliver-writer-key can change Azure resources); \
[--tenant-deployments-file <json>] (opt-in admin REST routes /v1/admin/tenant-deployments and /v1/admin/tenant-deployment-operations; JSON requires target_file and object, optional shared_key_file, ready, auto_seed_installer, refresh_pending_installers, installer_delivery_approvals, writer_publication_approvals and pending_writer_renewals (disjoint [{operation_id, request}] of exact bootstrap-writer publish and renew_pending requests respectively; needs a distinct managed controller; publication irreversibly selects the paired encrypted seed, never transfer or installation), watch_writer_publications (default false; isolated Linux tests only; private tenant-publication-<operation_id>.json approval for a new paired Create), local_writer_transfers (isolated Linux tests only; unique publication operation IDs to watch for a separate private tenant-transfer-<operation_id>.json loss acknowledgement, never HTTP), pending_writer_initializations (optional [{operation_id, approval_sha256}] for one initial read-only witness; requires matching renewal and controller_pending configuration approval); ready accepts a files object, installed or successor (observes configured renewals only); approved installation can create a writer in Azure; needs VLITE_ADMIN_DIR and an admin token, refuses --insecure-local and --durability none, and holds the admin directory so tenant-deployment and control-state commands answer admin_dir_busy while it runs)\n\
vlite-server failover report|execute --target-file <json> [options] (run without a verb for usage; execute requires the old writer at zero replicas and the exact report acknowledgement); unqualified automatic failover (GATE-005 open, off by default): vlite-server failover auto --config <json> | failover policy show|enable|disable --target-file <json> [options]\n\
vlite-server authority init|show|seed-publish --target-file <json> [options] (run without a verb for usage)\n\
vlite-server writer-image-probe --writer-image-root <dir> (read-only; a database named writer-image-probe needs a ./ prefix)\n\
vlite-server gateway-measure bootstrap --config <json> | mint --gateway-config <json> --token-file <path> --output <new-private-file> (disposable proposal evidence only; a database named gateway-measure needs a ./ prefix)\n\
Writer authority: --authority-target-file <json> [--authority-shared-key-file <path>] [--authority-recheck-ms <500..60000>] (default 5000; explicit files only; requires --serve-mode writer, persistent durability and REST without --grpc-bind); [--authority-binding <32 lowercase hex>] (opt-in template binding, legacy writer profile only: the authority's binding must equal it exactly, and an unbound authority needs none); [--archive-policy-file <json>] (enabled backup and archive policy; writer authority only, without VLITE_ADMIN_DIR; private state beside the database); [--archive-before-ack] (encrypted legacy or managed pending disposable-v1 writer with --durability full, --archive-policy-file and no automatic index maintenance; only supported database writes, acknowledged after archive publication); [--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] (disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)";

/// Every option the server launch parser `config()` accepts, in parser order.
/// `vlite-server --help` lists exactly these; `tests/server_cli.rs` checks
/// the list against the parser. This is capability evidence only: a listed
/// flag says the binary parses it, not that its behaviour is qualified.
const SERVER_FLAGS: &[&str] = &[
    "--archive-before-ack",
    "--authority-target-file",
    "--authority-shared-key-file",
    "--authority-recheck-ms",
    "--archive-policy-file",
    "--writer-profile",
    "--writer-image-root",
    "--writer-image-capacity-file",
    "--authority-binding",
    "--reader-apply-file",
    "--tenant-deployments-file",
    "--gateway-trust-file",
    "--providers-file",
    "--memory-bindings-file",
    "--lock-held-reads",
    "--group-commit",
    "--group-commit-requests",
    "--group-commit-bytes",
    "--group-commit-delay-ms",
    "--durability",
    "--flush-interval-ms",
    "--serve-mode",
    "--otlp-endpoint",
    "--create-if-missing",
    "--create-format",
    "--bind",
    "--grpc-bind",
    "--tls-cert",
    "--tls-key",
    "--grpc-tls-client-ca",
    "--grpc-tls-cert",
    "--grpc-tls-key",
    "--log-buffer",
    "--ann-snapshot",
    "--encryption-key-file",
    "--allow-remote",
    "--token-file",
    "--insecure-local",
];

struct Config {
    providers: vlite::server::providers::ProviderRegistry,
    memory_bindings_file: Option<PathBuf>,
    lock_held_reads: bool,
    group_commit: Option<GroupCommitConfig>,
    /// Per-open commit durability: `Periodic` every 60 s unless `--durability`
    /// says otherwise. `None` serves a fresh in-memory database and never
    /// touches `path`.
    durability: Durability,
    otlp_endpoint: Option<String>,
    path: PathBuf,
    dimensions: Option<usize>,
    format: FormatVersion,
    bind: SocketAddr,
    /// Optional second listener for the gRPC transport (feature `grpc`).
    grpc_bind: Option<SocketAddr>,
    /// Native TLS identity for the REST listener.
    rest_tls: Option<vlite::server::tls::TlsIdentity>,
    #[cfg(feature = "grpc")]
    grpc_tls: Option<vlite::server::tls::TlsIdentity>,
    /// Load `<active>.ann` after open; save it after both listeners drain.
    ann_snapshot: bool,
    encryption_key: Option<vlite::EncryptionKey>,
    token: Option<BearerToken>,
    token_file: Option<PathBuf>,
    read_only_token: Option<BearerToken>,
    read_only_file: Option<PathBuf>,
    admin_directory: Option<PathBuf>,
    log_buffer_capacity: usize,
    schedule: Schedule,
    accounts: AccountSettings,
    /// EPIC-002: `--serve-mode` / `VLITE_SERVE_MODE`, default standalone.
    serve_mode: ServeMode,
    /// Value-free `/ready` witness of the mounted HA secret files
    /// (`VLITE_HA_PROJECTION_*`), bound to `serve_mode`.
    secret_projection: Option<SecretProjection>,
    /// EPIC-004: `--gateway-trust-file`, validated (nothing contacted yet).
    gateway_trust: Option<GatewayTrustConfig>,
    reader_apply: Option<ReaderApplyConfig>,
    authority_target_file: Option<PathBuf>,
    /// `--authority-binding`: the opt-in template binding this writer
    /// presents to its authority.
    authority_binding: Option<String>,
    authority_shared_key_file: Option<PathBuf>,
    authority_recheck: Duration,
    archive_policy_file: Option<PathBuf>,
    archive_before_ack: bool,
    /// DD-009 S2 `--writer-image-root`: set exactly when the writer profile
    /// is `disposable-v1`, which has no positional database path.
    writer_image_root: Option<PathBuf>,
    /// DD-009 slice C `--writer-image-capacity-file`: the measured capacity
    /// profile a `disposable-v1` start requires (flag only).
    writer_image_capacity_file: Option<PathBuf>,
    /// The archive runtime's private directory when it is not derived from
    /// the database path: a disposable-v1 attempt's `backup-state`.
    archive_runtime_directory: Option<PathBuf>,
    /// `--tenant-deployments-file`: managed tenant REST routes and optional
    /// installer worker (validated; nothing contacted yet).
    tenant_deployments: Option<TenantDeploymentsConfig>,
}

/// Dashboard sign-in settings from the environment.
#[derive(Default)]
struct AccountSettings {
    trusted_proxy: bool,
    session_idle: Option<Duration>,
    session_lifetime: Option<Duration>,
    admin_username: Option<String>,
    admin_password_file: Option<PathBuf>,
}

fn env_flag(name: &str) -> Result<bool, Box<dyn Error>> {
    match std::env::var(name).as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("0" | "false") => Ok(false),
        Ok("1" | "true") => Ok(true),
        _ => Err(format!("{name} must be 0, 1, true or false").into()),
    }
}

fn account_settings() -> Result<AccountSettings, Box<dyn Error>> {
    let admin_username = match std::env::var("VLITE_ADMIN_USERNAME") {
        Err(std::env::VarError::NotPresent) => None,
        Ok(name) => Some(name),
        Err(_) => return Err("VLITE_ADMIN_USERNAME must be valid UTF-8".into()),
    };
    Ok(AccountSettings {
        trusted_proxy: env_flag("VLITE_TRUSTED_PROXY")?,
        session_idle: env_number::<u64>("VLITE_SESSION_IDLE_MINUTES")?
            .map(|minutes| Duration::from_secs(minutes.saturating_mul(60))),
        session_lifetime: env_number::<u64>("VLITE_SESSION_MAX_HOURS")?
            .map(|hours| Duration::from_secs(hours.saturating_mul(3600))),
        admin_username,
        admin_password_file: std::env::var_os("VLITE_ADMIN_PASSWORD_FILE").map(PathBuf::from),
    })
}

/// Off-by-default operational settings from the environment.
#[derive(Default)]
struct Schedule {
    auto_maintenance_interval: Option<Duration>,
    backup_interval: Option<Duration>,
    backup_retention_enabled: bool,
    backup_retain_last: Option<usize>,
    backup_retain_days: Option<u64>,
    backup_drill_every: Option<u64>,
    backup_drill_max_bytes: Option<u64>,
    slow_query_threshold: Option<Duration>,
    metrics_with_memory: bool,
}

fn env_number<T: std::str::FromStr>(name: &str) -> Result<Option<T>, Box<dyn Error>> {
    match std::env::var_os(name) {
        None => Ok(None),
        Some(value) => value
            .to_str()
            .and_then(|text| text.parse().ok())
            .map(Some)
            .ok_or_else(|| format!("{name} must be a non-negative integer").into()),
    }
}

fn schedule() -> Result<Schedule, Box<dyn Error>> {
    let retention = match std::env::var("VLITE_BACKUP_RETENTION_ENABLED").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("0" | "false") => false,
        Ok("1" | "true") => true,
        _ => return Err("VLITE_BACKUP_RETENTION_ENABLED must be 0, 1, true or false".into()),
    };
    Ok(Schedule {
        auto_maintenance_interval: env_number("VLITE_AUTO_MAINTENANCE_INTERVAL_SECS")?
            .map(Duration::from_secs),
        backup_interval: env_number("VLITE_BACKUP_INTERVAL_SECS")?.map(Duration::from_secs),
        backup_retention_enabled: retention,
        backup_retain_last: env_number("VLITE_BACKUP_RETAIN_LAST")?,
        backup_retain_days: env_number("VLITE_BACKUP_RETAIN_DAYS")?,
        backup_drill_every: env_number("VLITE_BACKUP_DRILL_EVERY")?,
        backup_drill_max_bytes: env_number("VLITE_BACKUP_DRILL_MAX_BYTES")?,
        slow_query_threshold: env_number("VLITE_SLOW_QUERY_MS")?.map(Duration::from_millis),
        metrics_with_memory: env_flag("VLITE_METRICS_WITH_MEMORY")?,
    })
}

fn options(config: &Config, database_path: Option<PathBuf>) -> ServerOptions {
    let s = &config.schedule;
    let archive_runtime_directory = config.archive_runtime_directory.clone().or_else(|| {
        config.archive_policy_file.as_ref().and_then(|_| {
            database_path.as_ref().map(|path| {
                let mut directory = path.as_os_str().to_os_string();
                directory.push(".cloud-backup");
                PathBuf::from(directory)
            })
        })
    });
    ServerOptions {
        admin_token: config.token.clone(),
        read_only_token: config.read_only_token.clone(),
        admin_token_file: config.token_file.clone(),
        read_only_token_file: config.read_only_file.clone(),
        admin_directory: config.admin_directory.clone(),
        auto_maintenance_interval: s.auto_maintenance_interval,
        backup_interval: s.backup_interval,
        backup_retention_enabled: s.backup_retention_enabled,
        backup_retain_last: s.backup_retain_last,
        backup_retain_days: s.backup_retain_days,
        backup_drill_every: s.backup_drill_every,
        backup_drill_max_bytes: s.backup_drill_max_bytes,
        slow_query_threshold: s.slow_query_threshold,
        log_buffer_capacity: Some(config.log_buffer_capacity),
        database_path,
        https: config.rest_tls.is_some(),
        loopback_only: config.bind.ip().is_loopback(),
        trusted_proxy: config.accounts.trusted_proxy,
        session_idle: config.accounts.session_idle,
        session_lifetime: config.accounts.session_lifetime,
        admin_username: config.accounts.admin_username.clone(),
        admin_password_file: config.accounts.admin_password_file.clone(),
        memory_bindings_file: config.memory_bindings_file.clone(),
        grpc_enabled: config.grpc_bind.is_some(),
        metrics_with_memory: s.metrics_with_memory,
        archive_policy_file: config.archive_policy_file.clone(),
        archive_runtime_directory,
    }
}

fn decode_hex_key(value: &str) -> Result<[u8; 32], Box<dyn Error>> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(
            "VLITE_ENCRYPTION_KEY_HEX must contain exactly 64 hexadecimal characters".into(),
        );
    }
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)?;
    }
    Ok(key)
}

/// DD-009 S2 writer profile (`--writer-profile`, else `VLITE_WRITER_PROFILE`).
/// `Legacy`, the default, is unchanged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WriterProfile {
    Legacy,
    DisposableV1,
}

impl WriterProfile {
    /// Exactly `legacy` or `disposable-v1`; the refusal never echoes the value.
    fn parse(value: &OsStr, source: &str) -> Result<Self, String> {
        match value.to_str() {
            Some("legacy") => Ok(Self::Legacy),
            Some("disposable-v1") => Ok(Self::DisposableV1),
            _ => Err(format!(
                "invalid_arguments: {source} must be legacy or disposable-v1"
            )),
        }
    }
}

fn config() -> Result<Config, Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    // DD-009 S2: a disposable-v1 writer restores its database into each
    // attempt and takes no positional path. That form starts with
    // --writer-profile, or with an option while VLITE_WRITER_PROFILE is set to
    // anything but legacy; otherwise the database path comes first, as before.
    let path_less = args
        .peek()
        .and_then(|first| first.to_str())
        .is_some_and(|first| {
            first == "--writer-profile"
                || (first.starts_with("--")
                    && std::env::var_os("VLITE_WRITER_PROFILE")
                        .is_some_and(|profile| profile != "legacy"))
        });
    let path = if path_less {
        None
    } else {
        Some(PathBuf::from(args.next().ok_or(USAGE)?))
    };
    let mut providers_file = std::env::var_os("VLITE_PROVIDERS_FILE").map(PathBuf::from);
    let mut seen_providers_file = false;
    let mut memory_bindings_file =
        std::env::var_os("VLITE_MEMORY_BINDINGS_FILE").map(PathBuf::from);
    let mut seen_memory_bindings_file = false;
    let mut otlp_endpoint = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT").ok();
    let mut dimensions = None;
    let mut format = None;
    let mut bind: SocketAddr = "127.0.0.1:8080".parse()?;
    let mut allow_remote = false;
    let mut seen_bind = false;
    let mut token_file = std::env::var_os("VLITE_AUTH_TOKEN_FILE");
    let mut insecure_local = false;
    let mut grpc_bind: Option<SocketAddr> = None;
    let mut ann_snapshot = false;
    let mut encryption_key_file: Option<PathBuf> = None;
    let mut tls_cert: Option<PathBuf> = None;
    let mut tls_key: Option<PathBuf> = None;
    let mut grpc_tls_client_ca: Option<PathBuf> = None;
    let mut grpc_tls_cert: Option<PathBuf> = None;
    let mut grpc_tls_key: Option<PathBuf> = None;
    let mut log_buffer_capacity = 2_000usize;
    let mut seen_log_buffer = false;
    let mut group_commit = None;
    let mut lock_held_reads = false;
    let mut mode: Option<&'static str> = None;
    let mut flush_interval_ms: Option<u64> = None;
    let mut serve_mode: Option<ServeMode> = None;
    let mut gateway_trust_file: Option<PathBuf> = None;
    let mut reader_apply_file: Option<PathBuf> = None;
    let mut authority_target_file: Option<PathBuf> = None;
    let mut authority_shared_key_file: Option<PathBuf> = None;
    let mut authority_recheck_ms = None;
    let mut authority_binding: Option<String> = None;
    let mut archive_policy_file: Option<PathBuf> = None;
    let mut archive_before_ack = false;
    let mut writer_profile: Option<WriterProfile> = None;
    let mut writer_image_root: Option<PathBuf> = None;
    let mut writer_image_capacity_file: Option<PathBuf> = None;
    let mut tenant_deployments_file: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--archive-before-ack") => {
                if archive_before_ack {
                    return Err("invalid_arguments: --archive-before-ack was repeated".into());
                }
                archive_before_ack = true;
            }
            Some(
                name @ ("--authority-target-file"
                | "--authority-shared-key-file"
                | "--authority-recheck-ms"
                | "--authority-binding"
                | "--archive-policy-file"
                | "--writer-profile"
                | "--writer-image-root"
                | "--writer-image-capacity-file"),
            ) => {
                let value = args
                    .next()
                    .ok_or("invalid_arguments: authority option needs a value")?;
                match name {
                    "--archive-policy-file" if archive_policy_file.is_none() => {
                        archive_policy_file = Some(value.into());
                    }
                    "--writer-profile" if writer_profile.is_none() => {
                        writer_profile = Some(WriterProfile::parse(&value, "--writer-profile")?);
                    }
                    "--writer-image-root" if writer_image_root.is_none() => {
                        writer_image_root = Some(value.into());
                    }
                    "--writer-image-capacity-file" if writer_image_capacity_file.is_none() => {
                        writer_image_capacity_file = Some(value.into());
                    }
                    "--authority-target-file" if authority_target_file.is_none() => {
                        authority_target_file = Some(value.into());
                    }
                    "--authority-shared-key-file" if authority_shared_key_file.is_none() => {
                        authority_shared_key_file = Some(value.into());
                    }
                    "--authority-recheck-ms" if authority_recheck_ms.is_none() => {
                        let value = value
                            .to_str()
                            .and_then(|value| value.parse::<u64>().ok())
                            .filter(|value| (500..=60000).contains(value))
                            .ok_or(
                                "invalid_arguments: --authority-recheck-ms must be 500..60000",
                            )?;
                        authority_recheck_ms = Some(value);
                    }
                    "--authority-binding" if authority_binding.is_none() => {
                        let value = value
                            .into_string()
                            .ok()
                            .filter(|value| {
                                value.len() == 32
                                    && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                            })
                            .ok_or(
                                "invalid_arguments: --authority-binding must be 32 lowercase hexadecimal characters",
                            )?;
                        authority_binding = Some(value);
                    }
                    _ => return Err("invalid_arguments: duplicate authority option".into()),
                }
            }
            Some("--reader-apply-file") if reader_apply_file.is_none() => {
                reader_apply_file = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--tenant-deployments-file") if tenant_deployments_file.is_none() => {
                tenant_deployments_file = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--gateway-trust-file") if gateway_trust_file.is_none() => {
                gateway_trust_file = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--providers-file") if !seen_providers_file => {
                providers_file = Some(args.next().ok_or(USAGE)?.into());
                seen_providers_file = true;
            }
            Some("--memory-bindings-file") if !seen_memory_bindings_file => {
                memory_bindings_file = Some(args.next().ok_or(USAGE)?.into());
                seen_memory_bindings_file = true;
            }
            Some("--lock-held-reads") if !lock_held_reads => lock_held_reads = true,
            Some("--group-commit") if group_commit.is_none() => {
                group_commit = Some(GroupCommitConfig::default());
            }
            Some(
                "--group-commit-requests" | "--group-commit-bytes" | "--group-commit-delay-ms",
            ) => {
                let config = group_commit
                    .as_mut()
                    .ok_or("group commit limits must follow --group-commit")?;
                let value = args.next().ok_or(USAGE)?;
                let value = value.to_str().ok_or(USAGE)?;
                match arg.to_str() {
                    Some("--group-commit-requests") => config.max_requests = value.parse()?,
                    Some("--group-commit-bytes") => config.max_bytes = value.parse()?,
                    Some("--group-commit-delay-ms") => {
                        config.max_delay = Duration::from_millis(value.parse()?)
                    }
                    _ => unreachable!(),
                }
            }
            Some("--durability") if mode.is_none() => {
                mode = Some(match args.next().ok_or(USAGE)?.to_str() {
                    Some("full") => "full",
                    Some("periodic") => "periodic",
                    Some("none") => "none",
                    _ => return Err("--durability must be periodic, full or none".into()),
                });
            }
            Some("--flush-interval-ms") if flush_interval_ms.is_none() => {
                flush_interval_ms = Some(args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.parse()?);
            }
            Some("--serve-mode") if serve_mode.is_none() => {
                serve_mode = Some(
                    args.next()
                        .ok_or(USAGE)?
                        .to_str()
                        .unwrap_or_default()
                        .parse()
                        .map_err(|_| "--serve-mode must be standalone, writer or reader")?,
                );
            }
            Some("--otlp-endpoint") => {
                otlp_endpoint = Some(args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.to_owned());
            }
            Some("--create-if-missing") if dimensions.is_none() => {
                let value = args.next().ok_or(USAGE)?;
                let count: usize = value.to_str().ok_or(USAGE)?.parse()?;
                if !(1..=vlite::MAX_DIMENSIONS).contains(&count) {
                    return Err(vlite::Error::InvalidDimensions(count).into());
                }
                dimensions = Some(count);
            }
            Some("--create-format") if format.is_none() => {
                format = Some(match args.next().ok_or(USAGE)?.to_str() {
                    Some("3") => FormatVersion::V3,
                    Some("4") => FormatVersion::V4,
                    Some("5") => FormatVersion::V5,
                    _ => return Err("--create-format must be 3, 4 or 5".into()),
                });
            }
            Some("--bind") if !seen_bind => {
                bind = args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.parse()?;
                seen_bind = true;
            }
            Some("--grpc-bind") if grpc_bind.is_none() => {
                grpc_bind = Some(args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.parse()?);
            }
            Some("--tls-cert") if tls_cert.is_none() => {
                tls_cert = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--tls-key") if tls_key.is_none() => {
                tls_key = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--grpc-tls-client-ca") if grpc_tls_client_ca.is_none() => {
                grpc_tls_client_ca = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--grpc-tls-cert") if grpc_tls_cert.is_none() => {
                grpc_tls_cert = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--grpc-tls-key") if grpc_tls_key.is_none() => {
                grpc_tls_key = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--log-buffer") if !seen_log_buffer => {
                log_buffer_capacity = args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.parse()?;
                if !(1..=100_000).contains(&log_buffer_capacity) {
                    return Err("--log-buffer must be 1..100000".into());
                }
                seen_log_buffer = true;
            }
            Some("--ann-snapshot") if !ann_snapshot => ann_snapshot = true,
            Some("--encryption-key-file") if encryption_key_file.is_none() => {
                encryption_key_file = Some(args.next().ok_or(USAGE)?.into());
            }
            Some("--allow-remote") if !allow_remote => allow_remote = true,
            Some("--token-file") if token_file.is_none() => {
                token_file = Some(args.next().ok_or(USAGE)?);
            }
            Some("--insecure-local") if !insecure_local => insecure_local = true,
            _ => return Err(USAGE.into()),
        }
    }
    // The flag wins; the environment is read only without it.
    let writer_profile = match writer_profile {
        Some(profile) => profile,
        None => match std::env::var_os("VLITE_WRITER_PROFILE") {
            None => WriterProfile::Legacy,
            Some(value) => WriterProfile::parse(&value, "VLITE_WRITER_PROFILE")?,
        },
    };
    if otlp_endpoint.is_some() && !cfg!(feature = "otel") {
        return Err(
            "--otlp-endpoint / OTEL_EXPORTER_OTLP_ENDPOINT requires the otel feature".into(),
        );
    }
    let serve_mode = match serve_mode {
        Some(mode) => mode,
        None => match std::env::var_os("VLITE_SERVE_MODE") {
            None => ServeMode::Standalone,
            Some(value) => value
                .to_str()
                .unwrap_or_default()
                .parse()
                .map_err(|_| "VLITE_SERVE_MODE must be standalone, writer or reader")?,
        },
    };
    // A value-free `/ready` witness of the mounted HA secret files, bound to
    // the role this process serves.
    let secret_projection = SecretProjection::from_env()?;
    if let Some(projection) = &secret_projection {
        projection.require_role(match serve_mode {
            ServeMode::Writer => "writer",
            ServeMode::Reader => "reader",
            ServeMode::Standalone => "standalone",
        })?;
    }
    if archive_before_ack && (archive_policy_file.is_none() || mode != Some("full")) {
        return Err("invalid_arguments: --archive-before-ack requires --archive-policy-file and --durability full".into());
    }
    let pending_writer = archive_before_ack && writer_profile == WriterProfile::DisposableV1;
    if pending_writer
        && (secret_projection.is_none()
            || writer_image_root.as_deref() != Some(Path::new("/data/writer-images"))
            || gateway_trust_file.as_deref() != Some(Path::new("/run/vlite/trust.json"))
            || token_file.as_deref() != Some(OsStr::new("/run/vlite-token/backend.token"))
            || authority_target_file.as_deref()
                != Some(Path::new("/run/vlite/archive-target.json"))
            || archive_policy_file.as_deref() != Some(Path::new("/run/vlite/archive-policy.json"))
            || writer_image_capacity_file.as_deref()
                != Some(Path::new("/run/vlite/writer-image-capacity.json")))
    {
        return Err("invalid_arguments: --archive-before-ack with disposable-v1 requires the managed writer projection and startup token".into());
    }
    if authority_target_file.is_some()
        || authority_shared_key_file.is_some()
        || authority_recheck_ms.is_some()
        || authority_binding.is_some()
        || archive_policy_file.is_some()
    {
        if authority_target_file.is_none() {
            return Err(
                "invalid_arguments: authority options require --authority-target-file".into(),
            );
        }
        if serve_mode != ServeMode::Writer {
            return Err("invalid_arguments: authority options require --serve-mode writer".into());
        }
        if grpc_bind.is_some() {
            return Err("invalid_arguments: writer authority cannot be used with --grpc-bind (no response barrier)".into());
        }
        if mode == Some("none") {
            return Err(
                "writer_authority_base_unverified: writer authority cannot be used with --durability none".into(),
            );
        }
    }
    // DD-009 S2 section 1. disposable-v1 requires --archive-policy-file (its
    // unarchived budget), an authority option, so the checks above also give
    // it --authority-target-file, --serve-mode writer, no --grpc-bind and
    // persistent durability.
    if writer_profile == WriterProfile::DisposableV1 && authority_binding.is_some() {
        return Err(
            "invalid_arguments: --authority-binding is not supported with --writer-profile disposable-v1"
                .into(),
        );
    }
    let path = match (writer_profile, path) {
        (WriterProfile::Legacy, _) if writer_image_root.is_some() => {
            return Err(
                "invalid_arguments: --writer-image-root needs --writer-profile disposable-v1"
                    .into(),
            );
        }
        (WriterProfile::Legacy, _) if writer_image_capacity_file.is_some() => {
            return Err(
                "invalid_arguments: --writer-image-capacity-file needs --writer-profile disposable-v1"
                    .into(),
            );
        }
        (WriterProfile::Legacy, Some(path)) => path,
        (WriterProfile::Legacy, None) => {
            return Err(
                "invalid_arguments: the legacy writer profile needs <database-path> first".into(),
            );
        }
        (WriterProfile::DisposableV1, Some(_)) => {
            return Err("invalid_arguments: --writer-profile disposable-v1 takes no <database-path>: each attempt restores its own database".into());
        }
        (WriterProfile::DisposableV1, None) => {
            if dimensions.is_some() || format.is_some() {
                return Err("invalid_arguments: --writer-profile disposable-v1 cannot be used with --create-if-missing/--create-format: it restores an archived base and never creates a database".into());
            }
            if writer_image_root.is_none() {
                return Err(
                    "invalid_arguments: --writer-profile disposable-v1 requires --writer-image-root"
                        .into(),
                );
            }
            if archive_policy_file.is_none() {
                return Err("invalid_arguments: --writer-profile disposable-v1 requires --archive-policy-file (its unarchived budget)".into());
            }
            // CR-S3-3: no local admin state (webhooks, compaction, local
            // backups, admin restores, tenant deployments) on an image.
            if std::env::var_os("VLITE_ADMIN_DIR").is_some() {
                return Err("invalid_arguments: --writer-profile disposable-v1 cannot be used with VLITE_ADMIN_DIR: a disposable writer keeps no local admin state".into());
            }
            // Decision 24(d), slice C: the measured capacity profile.
            if writer_image_capacity_file.is_none() {
                return Err("invalid_arguments: --writer-profile disposable-v1 requires --writer-image-capacity-file (its measured capacity profile)".into());
            }
            // Replaced by the attempt's database once its base is restored.
            PathBuf::new()
        }
    };
    // Section 8: the measured capacity profile a disposable-v1 writer reads
    // is a planned, required file of its secret-projection witness.
    let secret_projection = secret_projection
        .map(|projection| {
            projection.plan_writer_image_capacity(writer_image_capacity_file.is_some())
        })
        .transpose()?;
    if serve_mode == ServeMode::Reader {
        // A reader opens an existing file read-only; nothing it would write
        // or schedule is accepted.
        for (refused, option) in [
            (
                dimensions.is_some() || format.is_some(),
                "--create-if-missing/--create-format",
            ),
            (
                mode.is_some() || flush_interval_ms.is_some(),
                "--durability/--flush-interval-ms",
            ),
            (group_commit.is_some(), "--group-commit"),
            (ann_snapshot, "--ann-snapshot"),
            (grpc_bind.is_some(), "--grpc-bind"),
        ] {
            if refused {
                return Err(format!("--serve-mode reader cannot be used with {option}: a reader never writes its database").into());
            }
        }
        if std::env::var_os("VLITE_ADMIN_DIR").is_some() {
            return Err("--serve-mode reader cannot be used with VLITE_ADMIN_DIR: backups, credentials, accounts and schedules belong to the writer".into());
        }
    }
    let durability = match (mode.unwrap_or("periodic"), flush_interval_ms) {
        ("periodic", Some(interval)) => Durability::periodic_ms(interval)?,
        ("periodic", None) => Durability::default(),
        (_, Some(_)) => return Err("--flush-interval-ms requires --durability periodic".into()),
        ("full", None) => Durability::Full,
        _ => Durability::None,
    };
    let in_memory = durability == Durability::None;
    if in_memory {
        if dimensions.is_none() {
            return Err("--durability none requires --create-if-missing <dimensions>: the in-memory database always starts empty".into());
        }
        if ann_snapshot {
            return Err(
                "--ann-snapshot needs a database file; it cannot be used with --durability none"
                    .into(),
            );
        }
    }
    if format.is_some() && dimensions.is_none() {
        return Err("--create-format requires --create-if-missing".into());
    }
    if grpc_bind.is_some() && !cfg!(feature = "grpc") {
        return Err("--grpc-bind requires a build with the grpc feature".into());
    }
    if tls_cert.is_some() != tls_key.is_some() {
        return Err("--tls-cert and --tls-key must be given together".into());
    }
    if grpc_tls_client_ca.is_some() && grpc_tls_cert.is_none() {
        return Err("--grpc-tls-client-ca requires --grpc-tls-cert and --grpc-tls-key".into());
    }
    let rest_tls = match (&tls_cert, &tls_key) {
        (Some(cert), Some(key)) => Some(
            vlite::server::tls::TlsIdentity::from_files(cert, key, None)
                .map_err(|error| format!("invalid REST TLS identity: {error}"))?,
        ),
        _ => None,
    };
    if grpc_tls_cert.is_some() != grpc_tls_key.is_some() {
        return Err("--grpc-tls-cert and --grpc-tls-key must be given together".into());
    }
    if grpc_tls_cert.is_some() && grpc_bind.is_none() {
        return Err("--grpc-tls-cert requires --grpc-bind".into());
    }
    if let Some(grpc) = grpc_bind {
        // Port 0 asks for two distinct ephemeral ports; anything else must differ.
        if grpc == bind && grpc.port() != 0 {
            return Err("--grpc-bind must differ from --bind".into());
        }
        if !grpc.ip().is_loopback() && !allow_remote {
            return Err(
                "non-loopback --grpc-bind requires --allow-remote and bearer authentication; use --grpc-tls-cert/--grpc-tls-key or terminate TLS at a proxy"
                    .into(),
            );
        }
    }
    if !bind.ip().is_loopback() && !allow_remote {
        return Err(
            "non-loopback bind requires --allow-remote and bearer authentication; use --tls-cert/--tls-key or terminate TLS at a proxy"
                .into(),
        );
    }
    let token_env = std::env::var_os("VLITE_AUTH_TOKEN");
    if usize::from(token_file.is_some())
        + usize::from(token_env.is_some())
        + usize::from(insecure_local)
        != 1
    {
        return Err(
            "select exactly one of token file, VLITE_AUTH_TOKEN, or --insecure-local".into(),
        );
    }
    if insecure_local && grpc_bind.is_some_and(|grpc| !grpc.ip().is_loopback()) {
        return Err(
            "--insecure-local requires a loopback --grpc-bind, even with --allow-remote".into(),
        );
    }
    if insecure_local && !bind.ip().is_loopback() {
        return Err("--insecure-local requires a loopback bind, even with --allow-remote".into());
    }
    let token = if insecure_local {
        None
    } else if let Some(ref path) = token_file {
        read_token_file(std::path::Path::new(path), false)?
    } else {
        let text = token_env
            .expect("validated token source")
            .into_string()
            .map_err(|_| "token must be valid ASCII")?;
        Some(BearerToken::new(&text)?)
    };
    let read_only_file = std::env::var_os("VLITE_READ_ONLY_TOKEN_FILE").map(PathBuf::from);
    let read_only_env = std::env::var_os("VLITE_READ_ONLY_TOKEN");
    if read_only_file.is_some() && read_only_env.is_some() {
        return Err("select one read-only token source".into());
    }
    let read_only_token = if let Some(file) = &read_only_file {
        read_token_file(file, true)?
    } else {
        read_only_env
            .map(|value| {
                let text = value
                    .into_string()
                    .map_err(|_| "read-only token must be ASCII")?;
                BearerToken::new(&text)
            })
            .transpose()?
    };
    #[cfg(feature = "grpc")]
    let grpc_tls = match (&grpc_tls_cert, &grpc_tls_key) {
        (Some(cert), Some(key)) => Some(
            vlite::server::tls::TlsIdentity::from_files(cert, key, grpc_tls_client_ca.as_deref())
                .map_err(|error| format!("invalid gRPC TLS identity (cannot read --grpc-tls-cert/--grpc-tls-key/--grpc-tls-client-ca or invalid PEM): {error}"))?,
        ),
        _ => None,
    };
    #[cfg(not(feature = "grpc"))]
    let _ = (grpc_tls_cert, grpc_tls_key, grpc_tls_client_ca);
    if insecure_local && (read_only_token.is_some() || read_only_file.is_some()) {
        return Err("read-only credentials require admin bearer authentication".into());
    }
    let env_key = std::env::var_os("VLITE_ENCRYPTION_KEY");
    let env_hex = std::env::var_os("VLITE_ENCRYPTION_KEY_HEX");
    if reader_apply_file.is_some() && serve_mode != ServeMode::Reader {
        return Err("--reader-apply-file needs --serve-mode reader".into());
    }
    let mut reader_apply = reader_apply_file
        .as_deref()
        .map(|file| ReaderApplyConfig::load(file, Path::new(&path)))
        .transpose()?;
    if memory_bindings_file.is_some()
        && reader_apply
            .as_ref()
            .is_some_and(|config| config.enrollment_target.is_some())
    {
        return Err(
            "reader_memory_bindings_unsupported: strict readers cannot configure a memory-bindings file"
                .into(),
        );
    }
    if usize::from(encryption_key_file.is_some())
        + usize::from(env_key.is_some())
        + usize::from(env_hex.is_some())
        > 1
    {
        return Err("select only one encryption key source".into());
    }
    let encryption_key = if let Some(path) = encryption_key_file {
        let bytes = std::fs::read(path)?;
        Some(if bytes.len() == 32 {
            vlite::EncryptionKey::from_bytes(bytes.as_slice().try_into().expect("32-byte key"))
        } else {
            let end = bytes
                .iter()
                .rposition(|byte| !matches!(byte, b'\r' | b'\n'))
                .map_or(0, |n| n + 1);
            vlite::EncryptionKey::from_passphrase(&bytes[..end])?
        })
    } else if let Some(hex) = env_hex {
        let text = hex
            .into_string()
            .map_err(|_| "encryption key hex must be ASCII")?;
        let raw = decode_hex_key(&text)?;
        Some(vlite::EncryptionKey::from_bytes(raw))
    } else if let Some(passphrase) = env_key {
        Some(vlite::EncryptionKey::from_passphrase(
            passphrase.to_string_lossy().as_bytes(),
        )?)
    } else {
        None
    };
    // An encrypted HA archive is fetched, followed and opened with this
    // key; a plaintext set given a key (or the reverse) is refused.
    if let Some(apply) = reader_apply.as_mut() {
        apply.encryption_key = encryption_key.clone();
    }
    if encryption_key.is_some()
        && dimensions.is_some()
        && format.is_some_and(|f| f != FormatVersion::V5)
    {
        return Err("encryption requires --create-format 5".into());
    }
    let admin_directory = std::env::var_os("VLITE_ADMIN_DIR").map(PathBuf::from);
    if archive_policy_file.is_some() && admin_directory.is_some() {
        return Err("invalid_arguments: --archive-policy-file is for writers without VLITE_ADMIN_DIR; use PUT /v1/admin/cloud-backup".into());
    }
    let gateway_trust = match &gateway_trust_file {
        None => None,
        Some(file) => {
            // The envelope is this server's only data authority: refuse
            // anything that would serve data without one or keep its own
            // credentials, before a database is created or opened.
            for (refused, option) in [
                (insecure_local, "--insecure-local"),
                (grpc_bind.is_some(), "--grpc-bind"),
                (admin_directory.is_some(), "VLITE_ADMIN_DIR"),
                (in_memory, "--durability none"),
            ] {
                if refused {
                    return Err(format!("--gateway-trust-file cannot be used with {option}").into());
                }
            }
            let trust = GatewayTrustConfig::read(file)?;
            if pending_writer {
                trust.require_writer_projection()?;
            }
            Some(trust)
        }
    };
    let tenant_deployments = match &tenant_deployments_file {
        None => None,
        Some(file) => {
            // Admin-authenticated, persistent routes only; refused before a
            // database is created or opened.
            if admin_directory.is_none() {
                return Err("--tenant-deployments-file needs VLITE_ADMIN_DIR".into());
            }
            for (refused, option) in [
                (insecure_local, "--insecure-local"),
                (in_memory, "--durability none"),
            ] {
                if refused {
                    return Err(
                        format!("--tenant-deployments-file cannot be used with {option}").into(),
                    );
                }
            }
            Some(TenantDeploymentsConfig::read(file)?)
        }
    };
    if in_memory {
        if encryption_key.is_some() {
            return Err("encryption protects data at rest; --durability none never writes the database, so remove the encryption key".into());
        }
        if admin_directory.is_some() {
            return Err("VLITE_ADMIN_DIR (backups, credentials, accounts, webhooks, audit log and startup selection) persists state on disk; it cannot be used with --durability none".into());
        }
    }
    let schedule = schedule()?;
    if archive_before_ack
        && (encryption_key.is_none() || schedule.auto_maintenance_interval.is_some())
    {
        return Err("invalid_arguments: --archive-before-ack requires encryption and cannot run automatic index maintenance".into());
    }
    let config = Config {
        providers: providers_file
            .as_deref()
            .map(vlite::server::providers::ProviderRegistry::from_file)
            .transpose()?
            .unwrap_or_default(),
        memory_bindings_file,
        lock_held_reads,
        group_commit,
        durability,
        otlp_endpoint,
        path,
        dimensions,
        // New files are graph-enabled V5 unless an older format is requested.
        format: format.unwrap_or(FormatVersion::V5),
        bind,
        grpc_bind,
        rest_tls,
        #[cfg(feature = "grpc")]
        grpc_tls,
        ann_snapshot,
        encryption_key,
        token,
        token_file: token_file.map(PathBuf::from),
        read_only_token,
        read_only_file,
        admin_directory,
        log_buffer_capacity,
        schedule,
        accounts: account_settings()?,
        serve_mode,
        gateway_trust,
        reader_apply,
        authority_target_file,
        authority_binding,
        authority_shared_key_file,
        authority_recheck: Duration::from_millis(authority_recheck_ms.unwrap_or(5000)),
        archive_policy_file,
        archive_before_ack,
        writer_image_root,
        writer_image_capacity_file,
        archive_runtime_directory: None,
        tenant_deployments,
        secret_projection,
    };
    // Validate every option before creating or opening a database.
    options(&config, None).validate()?;
    if let Some(group) = config.group_commit {
        group.validate()?;
    }
    Ok(config)
}

fn open(config: &Config) -> vlite::Result<(Database, PathBuf)> {
    if config.durability == Durability::None {
        // Validated: dimensions are set; no key, admin directory or snapshot.
        let db = Database::create_in_memory(
            config.dimensions.expect("validated dimensions"),
            vlite::CreateOptions {
                format: Some(config.format),
                ..Default::default()
            },
        )?;
        return Ok((db, config.path.clone()));
    }
    let started = std::time::Instant::now();
    let selected = config
        .admin_directory
        .as_deref()
        .map(selected_database)
        .transpose()?
        .flatten();
    let select_ms = started.elapsed().as_millis();
    let path = selected.as_deref().unwrap_or(&config.path);
    let opening = std::time::Instant::now();
    let opened = |mode: &str| {
        vlite::server::log_stderr(
            "info",
            "server",
            json!({"event":"startup_open","mode":mode,"path":path.display().to_string(),
                "selected":selected.is_some(),"select_ms":select_ms,
                "open_ms":opening.elapsed().as_millis()})
            .to_string(),
        );
    };
    if config.serve_mode == ServeMode::Reader {
        // Validated: no admin directory, so `path` is the configured file.
        let db = config.encryption_key.as_ref().map_or_else(
            || Database::open_read_only(path),
            |key| Database::open_read_only_encrypted(path, key),
        )?;
        opened("reader");
        return Ok((db, path.to_path_buf()));
    }
    let db = match config.encryption_key.as_ref().map_or_else(
        || Database::open(path),
        |key| Database::open_encrypted(path, key),
    ) {
        Ok(db) => db,
        Err(vlite::Error::Io(error))
            if error.kind() == std::io::ErrorKind::NotFound
                && config.dimensions.is_some()
                && selected.is_none() =>
        {
            if let Some(key) = &config.encryption_key {
                Database::create_with_options(
                    &config.path,
                    config.dimensions.expect("guarded dimensions"),
                    vlite::CreateOptions {
                        format: Some(config.format),
                        encryption: Some(key.clone()),
                        ..Default::default()
                    },
                )?
            } else {
                Database::create_with_format(
                    &config.path,
                    config.dimensions.expect("guarded dimensions"),
                    config.format,
                )?
            }
        }
        Err(error) => return Err(error),
    };
    opened("writer");
    if let Some(expected) = config.dimensions
        && db.dimensions() != expected
    {
        return Err(vlite::Error::DimensionMismatch {
            expected,
            actual: db.dimensions(),
        });
    }
    let db = db.with_durability(config.durability)?;
    Ok((db, path.to_path_buf()))
}

/// Graceful-stop signals, registered before any listener binds: Ctrl-C
/// everywhere, SIGTERM on Unix (container stop) and Ctrl-Break on Windows
/// (the console event a supervisor can send to one process group).
struct Signals {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(windows)]
    ctrl_break: tokio::signal::windows::CtrlBreak,
}

impl Signals {
    fn new() -> std::io::Result<Self> {
        Ok(Self {
            #[cfg(unix)]
            terminate: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?,
            #[cfg(windows)]
            ctrl_break: tokio::signal::windows::ctrl_break()?,
        })
    }

    async fn recv(mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        let result = tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = self.terminate.recv() => Ok(()),
        };
        #[cfg(windows)]
        let result = tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = self.ctrl_break.recv() => Ok(()),
        };
        #[cfg(not(any(unix, windows)))]
        let result = tokio::signal::ctrl_c().await;
        result
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Loads `<active>.ann`. Every outcome is one stderr JSON line; no outcome
/// fails startup (the sidecar is a disposable cache).
fn load_ann_snapshot(database: &mut Database, path: &Path) {
    let started = Instant::now();
    let line = match database.load_ann_snapshot(path) {
        Ok(outcome) => {
            let (indexes, reason) = match outcome {
                AnnSnapshotLoad::Loaded { indexes } => (indexes, None),
                AnnSnapshotLoad::Rejected(rejection) => (0, Some(rejection.to_string())),
                _ => (0, None),
            };
            json!({"event":"ann_snapshot_load","outcome":outcome.code(),"reason":reason,
                "indexes":indexes,"duration_ms":elapsed_ms(started)})
        }
        Err(error) => json!({"event":"ann_snapshot_load","outcome":"error",
            "reason":error.to_string(),"indexes":0,"duration_ms":elapsed_ms(started)}),
    };
    vlite::server::log_stderr("info", "maintenance", line.to_string());
}

/// Saves after both listeners drained. A failed save is logged and never
/// blocks `close` or changes the exit code (the prior sidecar stays intact).
async fn save_ann_snapshot(service: &Service, path: &Path) {
    let started = Instant::now();
    let line = match service.save_ann_snapshot(path).await {
        Ok(report) => json!({"event":"ann_snapshot_save","outcome":"saved","reason":null,
            "indexes":report.indexes,"bytes":report.bytes,"duration_ms":elapsed_ms(started)}),
        Err(error) => json!({"event":"ann_snapshot_save","outcome":"failed",
            "reason":error.to_string(),"indexes":0,"bytes":0,"duration_ms":elapsed_ms(started)}),
    };
    vlite::server::log_stderr("info", "maintenance", line.to_string());
}

#[cfg(feature = "grpc")]
type GrpcHealth = vlite::server::grpc::GrpcHealth;
/// Uninhabited: without the feature there is never a gRPC listener.
#[cfg(not(feature = "grpc"))]
#[derive(Clone)]
enum GrpcHealth {}

/// Resolves once the shared stop flag is raised, after reporting gRPC
/// health `NOT_SERVING`, so health flips before either listener drains.
async fn stopped(mut stop: tokio::sync::watch::Receiver<bool>, health: Option<GrpcHealth>) {
    let _ = stop.wait_for(|stop| *stop).await;
    #[cfg(feature = "grpc")]
    if let Some(health) = health {
        health.set_not_serving().await;
    }
    #[cfg(not(feature = "grpc"))]
    let _ = health;
}

async fn run() -> Result<i32, Box<dyn Error>> {
    let mut config = config()?;
    // DD-009 S7 hook item 2, fault-barrier builds only: with
    // `VLITE_HA_CONTROL`, the private control channel starts first and holds
    // the startup at its `go` gate, before any authority, listener or file.
    #[cfg(feature = "ha-fault-barriers")]
    tokio::task::spawn_blocking(vlite::server::start_ha_control).await??;
    #[cfg(feature = "otel")]
    let telemetry = vlite::server::telemetry::configure(config.otlp_endpoint.as_deref())?;
    #[cfg(not(feature = "otel"))]
    let _ = &config.otlp_endpoint;
    let finish = move |result: Result<i32, Box<dyn Error>>| -> Result<i32, Box<dyn Error>> {
        let code = result?;
        #[cfg(feature = "otel")]
        if let Some(provider) = telemetry {
            provider.shutdown()?;
        }
        Ok(code)
    };
    let signals = Signals::new()?;
    // Taken below; the startup baseline needs to know after binding.
    let authority_writer = config.authority_target_file.is_some();
    let mut authority = match config.authority_target_file.take() {
        Some(target) => {
            let key = config.authority_shared_key_file.take();
            let policy = config.archive_policy_file.clone();
            let memory_bindings = config.memory_bindings_file.is_some();
            let capacity_file = config.writer_image_capacity_file.clone();
            let binding = config.authority_binding.take();
            Some(
                tokio::task::spawn_blocking(move || {
                    let mut authority = WriterAuthority::connect(&target, key.as_deref())?;
                    if let Some(policy) = policy {
                        authority.validate_archive_policy(&policy)?;
                    }
                    authority.set_memory_bindings(memory_bindings);
                    authority.set_capacity_file(capacity_file);
                    authority.set_binding(binding);
                    Ok::<_, String>(authority)
                })
                .await
                .map_err(
                    |_| "internal_error: writer authority connection stopped unexpectedly",
                )??,
            )
        }
        None => None,
    };
    // Bind both listeners before opening, so a port conflict never opens
    // (or creates) the database. Authority-enabled writers instead claim
    // their database lineage before binding any listener.
    let listener = if authority.is_none() {
        Some(TcpListener::bind(config.bind).await?)
    } else {
        None
    };
    let grpc_listener = match config.grpc_bind {
        Some(bind) => Some(TcpListener::bind(bind).await?),
        None => None,
    };
    let in_memory = config.durability == Durability::None;
    // A gateway-trusted backend needs one confirmed control-state read
    // before it opens (or creates) its database.
    let trust = match config.gateway_trust.take() {
        Some(trust) => Some(
            tokio::task::spawn_blocking(move || GatewayTrust::start(trust))
                .await
                .map_err(|error| error.to_string())??,
        ),
        None => None,
    };
    let mut apply = match config.reader_apply.take() {
        Some(config) => {
            let enrolled = tokio::task::spawn_blocking(move || ReaderApply::enroll(config))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            match enrolled {
                Ok(apply) => Some(apply),
                Err(error) => {
                    stop_trust(trust).await;
                    return Err(error.into());
                }
            }
        }
        None => None,
    };
    // Managed compaction runtime: control state (tokens, accounts, the
    // compaction journal) loads before any database opens, so an interrupted
    // compaction is reconciled first and recovery mode can still sign in.
    let mut managed =
        if !in_memory && config.admin_directory.is_some() && config.grpc_bind.is_none() {
            match Managed::prepare(&options(&config, None)) {
                Ok(managed) => Some(managed),
                Err(error) => {
                    stop_apply(apply.take()).await;
                    stop_trust(trust).await;
                    return Err(error.into());
                }
            }
        } else {
            None
        };
    // Opt-in managed tenant deployment routes: hold the admin directory's
    // control-state lock before any database opens, so a refusal creates
    // nothing. Connecting builds a client only; no store request is made.
    let tenant_deployments = match config.tenant_deployments.take() {
        Some(deployments) => {
            let admin = config
                .admin_directory
                .clone()
                .expect("validated: --tenant-deployments-file needs VLITE_ADMIN_DIR");
            let opened = tokio::task::spawn_blocking(move || deployments.open(&admin))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            match opened {
                Ok(opened) => Some(opened),
                Err(error) => {
                    stop_apply(apply.take()).await;
                    stop_trust(trust).await;
                    return Err(error.into());
                }
            }
        }
        None => None,
    };
    let mut recovery = managed.as_ref().and_then(Managed::recovery_reason);
    // An authority-enabled writer's one open, already attempted in its
    // startup's blocking recovery task.
    let mut authority_opened = None;
    if let Some(mut startup) = authority.take() {
        let safe = (|| -> Result<(), Box<dyn Error>> {
            let selected = config
                .admin_directory
                .as_deref()
                .map(selected_database)
                .transpose()?
                .flatten()
                .is_some();
            WriterAuthority::check_database_configuration(
                !in_memory,
                selected,
                recovery.is_some(),
            )?;
            Ok(())
        })();
        startup.set_encryption_key(config.encryption_key.clone());
        if let Err(error) = safe {
            stop_apply(apply.take()).await;
            stop_trust(trust).await;
            return Err(error);
        }
        let path = config.path.clone();
        // DD-009 S2: a disposable-v1 writer restores its base into a fresh
        // attempt under its image root instead of a configured path.
        let image = config.writer_image_root.clone();
        let writer_trust = trust.clone();
        let restored_event = if image.is_some() {
            "writer_image_restored"
        } else {
            "writer_authority_base_restored"
        };
        // The normal open runs on the same blocking thread as the restore, so
        // the allocator can reuse the restore's freed memory for the open.
        let mut opening = config;
        let prepared = tokio::task::spawn_blocking(move || {
            let report = match &image {
                Some(root) if opening.archive_before_ack => Some(
                    startup.prepare_pending_image(
                        root,
                        writer_trust.ok_or("missing managed writer trust")?,
                        opening
                            .secret_projection
                            .clone()
                            .ok_or("missing managed writer projection")?,
                    )?,
                ),
                Some(root) => Some(startup.prepare_image(root)?),
                None => startup.prepare_database(&path)?,
            };
            // The attempt's database, and its private backup-state as the
            // archive runtime directory (decision 22a).
            if let Some((database, backup_state)) = startup.image_paths() {
                opening.path = database;
                opening.archive_runtime_directory = Some(backup_state);
            }
            if let Some(mut report) = report {
                report["event"] = json!(restored_event);
                vlite::server::log_stderr("info", "authority", report.to_string());
            }
            let opened = open(&opening);
            Ok::<_, String>((startup, opening, opened))
        })
        .await
        .map_err(|_| "internal_error: writer authority recovery stopped unexpectedly".to_owned())
        .and_then(|result| result);
        match prepared {
            Ok((startup, opening, opened)) => {
                config = opening;
                authority = Some(startup);
                authority_opened = Some(opened);
            }
            Err(error) => {
                stop_apply(apply.take()).await;
                stop_trust(trust).await;
                return Err(error.into());
            }
        }
    }
    let opened = if recovery.is_some() {
        None
    } else {
        match authority_opened.unwrap_or_else(|| open(&config)) {
            Ok(opened) => Some(opened),
            Err(error) if managed.as_ref().is_some_and(Managed::has_selection) => {
                vlite::server::log_stderr(
                    "error",
                    "server",
                    json!({"event":"compaction_recovery","code":"selected_candidate_open_failed",
                        "reason":error.to_string()})
                    .to_string(),
                );
                recovery = Some("selected_candidate_open_failed");
                None
            }
            Err(error) => {
                stop_apply(apply.take()).await;
                stop_trust(trust).await;
                return Err(error.into());
            }
        }
    };
    let Some((mut database, active)) = opened else {
        if authority.is_some() {
            stop_apply(apply.take()).await;
            stop_trust(trust).await;
            return Err(
                "writer_authority_base_unverified: cannot claim a database in recovery mode".into(),
            );
        }
        let listener = listener.expect("legacy recovery listener");
        let address = listener.local_addr()?;
        let managed = managed.take().expect("recovery needs the managed runtime");
        let code = recovery.unwrap_or("recovery_required");
        vlite::server::log_stderr(
            "error",
            "server",
            json!({"event":"compaction_recovery_mode","code":code,
                "message":"serving authenticated recovery mode; data routes answer 503 recovery_required"})
            .to_string(),
        );
        let (router, handle) = managed.serve_recovery(code)?;
        // Unreachable with a gateway trust (it refuses VLITE_ADMIN_DIR);
        // recovery mode has no trust semantics either way.
        stop_trust(trust).await;
        return finish(
            serve(
                config,
                listener,
                address,
                None,
                signals,
                router,
                Some(handle),
                None,
                None,
                None,
                None,
            )
            .await,
        );
    };
    if in_memory {
        vlite::server::log_stderr(
            "warn",
            "server",
            json!({"event":"durability_none","path":active.display().to_string(),
                "message":"--durability none: the database is held in memory only and nothing is written to disk; all data is lost when the server stops or restarts"})
                .to_string(),
        );
    }
    let snapshot = config
        .ann_snapshot
        .then(|| Database::ann_snapshot_path(&active));
    if let Some(path) = &snapshot {
        load_ann_snapshot(&mut database, path);
    }
    let service = match config.encryption_key.clone() {
        Some(key) => Service::try_new_with_encryption_key(database, key)?,
        None => Service::try_new(database)?,
    };
    let service = service.with_providers(std::mem::take(&mut config.providers));
    let service = if config.archive_before_ack {
        service.with_archive_before_ack()?
    } else {
        service
    };
    let service = match config.group_commit {
        Some(group) => service.with_group_commit(group)?,
        None => service,
    };
    let service = service.with_snapshot_reads(!config.lock_held_reads)?;
    let service = match config.serve_mode {
        ServeMode::Standalone => service,
        mode => service.with_serve_mode(mode)?,
    };
    let service = match authority {
        Some(authority) => {
            let enrolling = service.clone();
            let claimed =
                tokio::task::spawn_blocking(move || enrolling.with_writer_authority(authority))
                    .await
                    .map_err(|_| {
                        "internal_error: writer authority startup stopped unexpectedly".to_owned()
                    })
                    .and_then(|result| result);
            match claimed {
                Ok(service) => service,
                Err(error) => {
                    stop_apply(apply.take()).await;
                    let _ = service.close().await;
                    stop_trust(trust).await;
                    return Err(error.into());
                }
            }
        }
        None => service,
    };
    // Neither a refused disposable runtime (decision 22c) nor a failed
    // mandatory archive baseline may open the data listener.
    let bind_after_configuration = config.writer_image_root.is_some() || config.archive_before_ack;
    let bound = if bind_after_configuration {
        None
    } else {
        match bind_data(listener, config.bind).await {
            Ok(bound) => Some(bound),
            Err(error) => {
                stop_apply(apply.take()).await;
                let _ = service.close().await;
                stop_trust(trust).await;
                return Err(error.into());
            }
        }
    };
    let service = match &trust {
        Some(trust) => service.with_gateway_trust(trust),
        None => service,
    };
    let service = match &apply {
        Some(apply) => service.with_reader_apply(apply),
        None => service,
    };
    let service = match &tenant_deployments {
        Some(deployments) => service.with_managed_tenant_deployments(deployments),
        None => service,
    };
    let service = service.with_secret_projection(config.secret_projection.clone());
    let registered = (|| -> Result<(), Box<dyn Error>> {
        if let Some(tls) = &config.rest_tls {
            service.register_tls(tls.clone())?;
        }
        #[cfg(feature = "grpc")]
        if let Some(tls) = &config.grpc_tls {
            service.register_tls(tls.clone())?;
        }
        Ok(())
    })();
    if let Err(error) = registered {
        stop_apply(apply.take()).await;
        let _ = service.close().await;
        stop_trust(trust).await;
        return Err(error);
    }
    let database_path = (!in_memory).then_some(active.clone());
    let started = match managed {
        Some(managed) => managed
            .serve(service.clone(), active, config.durability)
            .map(|(router, handle)| (router, Some(handle), None)),
        None if bind_after_configuration => {
            let bind = config.bind;
            configure_then_bind(
                service.clone(),
                options(&config, database_path),
                move || bind_data(None, bind),
            )
            .await
            .map(|(router, bound)| (router, None, Some(bound)))
        }
        None if config.archive_policy_file.is_some() => {
            let configuring = service.clone();
            let options = options(&config, database_path);
            tokio::task::spawn_blocking(move || configured_admin_router(configuring, options))
                .await
                .map_err(|_| {
                    std::io::Error::other(
                        "internal_error: archive policy startup stopped unexpectedly",
                    )
                })
                .and_then(|result| result)
                .map(|router| (router, None, None))
        }
        None => configured_admin_router(service.clone(), options(&config, database_path))
            .map(|router| (router, None, None)),
    };
    let (router, handle, late) = match started {
        Ok(started) => started,
        Err(error) => {
            // Never leave a scheduler or the database open on failed startup.
            stop_apply(apply.take()).await;
            let _ = service.close().await;
            stop_trust(trust).await;
            return Err(error.into());
        }
    };
    let (listener, address) = bound
        .or(late)
        .expect("the data listener is bound before or after the router");
    // Both file policies and retained admin policies need the claimed writer's
    // startup baseline. The runtime checks whether archiving is enabled.
    if authority_writer && !config.archive_before_ack {
        if config.writer_image_root.is_some() {
            // Decision 22(e): a disposable writer's first baseline publication
            // runs on a detached post-bind worker, so its listener serves
            // while the data latch is still closed.
            drop(service.spawn_initial_archive_base());
        } else {
            service.initialize_archive_base().await;
        }
    }
    if let Some(apply) = &mut apply {
        apply.start(service.clone());
    }
    finish(
        serve(
            config,
            listener,
            address,
            grpc_listener,
            signals,
            router,
            handle,
            Some(service),
            snapshot,
            trust,
            apply,
        )
        .await,
    )
}

/// The data listener, already bound or bound now, and its address.
async fn bind_data(
    listener: Option<TcpListener>,
    bind: SocketAddr,
) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener = match listener {
        Some(listener) => listener,
        None => TcpListener::bind(bind).await?,
    };
    let address = listener.local_addr()?;
    Ok((listener, address))
}

/// Stops a gateway trust's control-state poller (blocking join, off the
/// runtime).
async fn stop_trust(trust: Option<GatewayTrust>) {
    if let Some(trust) = trust {
        let _ = tokio::task::spawn_blocking(move || trust.stop()).await;
    }
}

async fn stop_apply(apply: Option<ReaderApply>) {
    if let Some(apply) = apply {
        let _ = tokio::task::spawn_blocking(move || apply.stop()).await;
    }
}

/// Serves REST (and gRPC) until a stop signal, then drains and closes.
#[allow(clippy::too_many_arguments)]
async fn serve(
    config: Config,
    listener: TcpListener,
    address: std::net::SocketAddr,
    grpc_listener: Option<TcpListener>,
    signals: Signals,
    router: axum::Router,
    handle: Option<ManagedHandle>,
    service: Option<Service>,
    snapshot: Option<PathBuf>,
    trust: Option<GatewayTrust>,
    apply: Option<ReaderApply>,
) -> Result<i32, Box<dyn Error>> {
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let recheck = service
        .as_ref()
        .filter(|service| service.writer_stop_signal().is_some())
        .map(|service| {
            let service = service.clone();
            let stop_rx = stop_rx.clone();
            let stop_tx = stop_tx.clone();
            let interval = config.authority_recheck;
            tokio::spawn(async move {
                let result = service.recheck_writer_authority(interval, stop_rx).await;
                if result.is_err() {
                    let _ = stop_tx.send(true);
                }
                result
            })
        });
    let signal = tokio::spawn({
        let stop_tx = stop_tx.clone();
        let draining = service.clone();
        let trust = trust.clone();
        let authority = service.as_ref().and_then(Service::writer_stop_signal);
        async move {
            let authority_stop = async move {
                let Some(mut authority) = authority else {
                    return std::future::pending::<()>().await;
                };
                loop {
                    if *authority.borrow_and_update() {
                        return;
                    }
                    if authority.changed().await.is_err() {
                        return std::future::pending::<()>().await;
                    }
                }
            };
            let (result, authority_stop) = tokio::select! {
                result = signals.recv() => (result, false),
                () = authority_stop => (Ok(()), true),
            };
            // DD-009 S7 hook item 4, fault-barrier builds only: an active
            // control may park the shutdown here, before the drain begins. A
            // control failure still stops the listeners.
            #[cfg(feature = "ha-fault-barriers")]
            if let Err(error) = vlite::server::park_ha_shutdown().await {
                let _ = stop_tx.send(true);
                return Err(std::io::Error::other(error));
            }
            // Writer/reader: `/ready` answers 503 `draining` from here on.
            if let Some(service) = &draining {
                service.begin_drain();
                if authority_stop {
                    service.begin_writer_drain()?;
                }
            }
            // Gateway-trusted: keep serving while the not-ready state
            // propagates, then close the listener.
            if let Some(trust) = &trust {
                trust.begin_drain();
                tokio::time::sleep(trust.readiness_propagation()).await;
            }
            let _ = stop_tx.send(true);
            result
        }
    });

    #[cfg(feature = "grpc")]
    let grpc = match grpc_listener {
        // Built after the REST router so it shares its tokens, audit log and
        // memory reservations (configured_admin_router refuses to follow it).
        Some(listener) => {
            let server = vlite::server::grpc::grpc_router(
                service
                    .clone()
                    .expect("gRPC runs only with an unmanaged service"),
            )
            .await;
            let server = match config.grpc_tls.clone() {
                Some(tls) => server.with_reloadable_tls(tls),
                None => server,
            };
            Some((server, listener))
        }
        None => None,
    };
    #[cfg(not(feature = "grpc"))]
    let grpc: Option<((), TcpListener)> = {
        // `config` rejects --grpc-bind without the feature.
        debug_assert!(grpc_listener.is_none());
        None
    };
    #[cfg(feature = "grpc")]
    let health = grpc.as_ref().map(|(server, _)| server.health());
    #[cfg(not(feature = "grpc"))]
    let health: Option<GrpcHealth> = None;

    let scheme = if config.rest_tls.is_some() {
        "https"
    } else {
        "http"
    };
    vlite::server::log_stderr(
        "info",
        "server",
        json!({"event":"server_start","address":address.to_string()}).to_string(),
    );
    println!("LISTENING {scheme}://{address}");
    if let Some((_, listener)) = &grpc {
        #[cfg(feature = "grpc")]
        let scheme = if config.grpc_tls.is_some() {
            "grpcs"
        } else {
            "grpc"
        };
        #[cfg(not(feature = "grpc"))]
        let scheme = "grpc";
        println!("LISTENING {scheme}://{}", listener.local_addr()?);
    }
    let rest = {
        let stop_tx = stop_tx.clone();
        let shutdown = stopped(stop_rx.clone(), health.clone());
        async move {
            let result = if let Some(tls) = config.rest_tls {
                axum::serve(vlite::server::tls::TlsListener::new(listener, tls)?, router)
                    .with_graceful_shutdown(shutdown)
                    .await
            } else {
                axum::serve(listener, router)
                    .with_graceful_shutdown(shutdown)
                    .await
            };
            // Either listener failing stops the other one.
            let _ = stop_tx.send(true);
            result.map_err(|error| -> Box<dyn Error> { error.into() })
        }
    };
    let grpc = async move {
        let Some((server, listener)) = grpc else {
            return Ok(());
        };
        #[cfg(feature = "grpc")]
        let result = server
            .serve_with_shutdown(listener, stopped(stop_rx, health))
            .await
            .map_err(|error| -> Box<dyn Error> { error.into() });
        #[cfg(not(feature = "grpc"))]
        let result: Result<(), Box<dyn Error>> = {
            let _ = (server, listener, stop_rx, health);
            Ok(())
        };
        let _ = stop_tx.send(true);
        result
    };
    let (rest, grpc) = tokio::join!(rest, grpc);
    // A managed runtime may have replaced the generation (compaction): stop
    // its scheduler and any pre-selection job, then save/close the current one.
    let (service, snapshot) = match &handle {
        Some(handle) => {
            handle.shutdown().await;
            let snapshot = snapshot
                .is_some()
                .then(|| handle.path().map(|path| Database::ann_snapshot_path(&path)))
                .flatten();
            (handle.current(), snapshot)
        }
        None => (service, snapshot),
    };
    if let (Some(path), Some(service)) = (&snapshot, &service) {
        save_ann_snapshot(service, path).await;
    }
    stop_apply(apply).await;
    let closing = match &service {
        Some(service) => service.close().await,
        None => Ok(()),
    };
    stop_trust(trust).await;
    if let Some(recheck) = recheck {
        recheck.await??;
    }
    let exit_code = service.as_ref().and_then(Service::writer_exit_code);
    vlite::server::log_stderr(
        "info",
        "server",
        json!({"event":"server_shutdown"}).to_string(),
    );
    rest?;
    grpc?;
    closing?;
    if signal.is_finished() {
        signal.await??;
    } else {
        signal.abort();
    }
    if exit_code.is_some()
        && let Some(service) = &service
    {
        // An OS signal may have won just before authority was lost.
        service.begin_writer_drain()?;
        service.writer_stopped()?;
    }
    Ok(exit_code.unwrap_or(0))
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Only `--help` as the sole argument: no environment, file or database is
    // read. With any other argument it keeps its previous meaning (a database
    // path first, an unknown option later), so a database literally named
    // --help is still served when options follow it, or with a ./ prefix.
    if args.len() == 1 && args[0] == "--help" {
        println!(
            "{USAGE}\nvlite-server --help (only as the sole argument): print this text and exit without reading the environment or opening, creating or locking anything\nserver flags: {}",
            SERVER_FLAGS.join(" ")
        );
        return std::process::ExitCode::SUCCESS;
    }
    if let Some(command) = args
        .first()
        .and_then(|first| first.to_str())
        .filter(|first| matches!(*first, "cloud-sets" | "cloud-restore"))
    {
        return cloud(command.to_owned(), args[1..].to_vec()).await;
    }
    match args.first().and_then(|first| first.to_str()) {
        Some("gateway") => return gateway(args[1..].to_vec()).await,
        Some(
            command @ ("gateway-keygen" | "gateway-measure" | "control-state" | "failover"
            | "authority" | "maintenance" | "tenant-deployment" | "writer-image-probe"),
        ) => {
            return gateway_tool(command.to_owned(), args[1..].to_vec()).await;
        }
        _ => {}
    }
    let authority_options = args.iter().any(|arg| {
        matches!(
            arg.to_str(),
            Some(
                "--authority-target-file"
                    | "--authority-shared-key-file"
                    | "--authority-recheck-ms"
                    | "--authority-binding"
                    | "--archive-policy-file"
                    | "--archive-before-ack"
                    | "--writer-profile"
                    | "--writer-image-root"
                    | "--writer-image-capacity-file"
            )
        )
    }) || std::env::var_os("VLITE_WRITER_PROFILE")
        .is_some_and(|profile| profile != "legacy");
    match run().await {
        Ok(code) => std::process::ExitCode::from(code as u8),
        Err(error) => {
            vlite::server::log_stderr("error", "server", serde_json::json!({"event":"startup_or_shutdown_failure","message":error.to_string()}).to_string());
            if authority_options {
                // Decision 22c: a typed refusal also names its code and status.
                eprintln!("{}", WriterAuthority::refusal_line(&error.to_string()));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

/// `vlite-server gateway --config <json>`: the DB-free gateway (EPIC-004),
/// until SIGTERM/SIGINT (Ctrl+Break/Ctrl+C on Windows), then drained.
async fn gateway(args: Vec<OsString>) -> std::process::ExitCode {
    let result = match Signals::new() {
        Ok(signals) => vlite::server::run_gateway(args, signals.recv()).await,
        Err(error) => Err(format!("signal handling failed: {error}")),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            vlite::server::log_stderr(
                "error",
                "gateway",
                json!({"event":"startup_or_shutdown_failure","message":message}).to_string(),
            );
            std::process::ExitCode::FAILURE
        }
    }
}

/// `gateway-keygen` and `control-state`: JSON on stdout, `{"error":...}`
/// on stderr. Both do blocking file or store I/O, so they run off the
/// runtime.
async fn gateway_tool(command: String, args: Vec<OsString>) -> std::process::ExitCode {
    // DD-009 S7 bootstrap (fault-barrier builds only): `authority
    // prepare-transfer` prints one JSON line.
    let bootstrap = cfg!(feature = "ha-fault-barriers")
        && command == "authority"
        && args.first().is_some_and(|verb| verb == "prepare-transfer");
    let maintenance = command == "maintenance";
    let compact = command == "gateway-measure" || command == "writer-image-probe" || bootstrap;
    let result = tokio::task::spawn_blocking(move || match command.as_str() {
        "gateway-keygen" => vlite::server::gateway_keygen(&args),
        "gateway-measure" => vlite::server::gateway_measure::command(&args),
        "writer-image-probe" => vlite::server::writer_image_probe(&args),
        "failover" => vlite::server::failover_command(&args),
        "authority" => vlite::server::authority_command(&args),
        "maintenance" => vlite::server::maintenance_command(&args),
        "tenant-deployment" => vlite::server::tenant_deployment_command(&args),
        _ => vlite::server::control_state_command(&args),
    })
    .await
    .unwrap_or_else(|error| Err(format!("internal_error: {error}")));
    match result {
        Ok(report) => {
            if compact {
                println!("{report}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string())
                );
            }
            std::process::ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{}", json!({"error":message}));
            if bootstrap && message.starts_with("transfer_unresolved: ") {
                // The one CAS's outcome is unknown: distinct from a refusal,
                // so a driver never takes it for one it may simply rerun.
                std::process::ExitCode::from(TRANSFER_UNRESOLVED_EXIT)
            } else if maintenance
                && (message.starts_with("maintenance_unresolved: ")
                    || message.starts_with("writer_authority_unresolved: "))
            {
                // An unconfirmed journal or handoff write: rerun the same
                // command to resume; never treat it as a refusal.
                std::process::ExitCode::from(MAINTENANCE_UNRESOLVED_EXIT)
            } else {
                std::process::ExitCode::FAILURE
            }
        }
    }
}

/// `authority prepare-transfer`'s exit status when its one CAS's outcome is
/// unknown (DD-009 S7 bootstrap, fault-barrier builds only).
const TRANSFER_UNRESOLVED_EXIT: u8 = 4;

/// `maintenance`'s exit status when a write's outcome is unknown.
const MAINTENANCE_UNRESOLVED_EXIT: u8 = 4;

const CLOUD_USAGE: &str = "usage: vlite-server cloud-sets --target-file <json> [--shared-key-file <path>] | vlite-server cloud-restore --target-file <json> [--shared-key-file <path>] --set <set-id> --output <new-dir> --admin-username <name> --admin-password-file <path> [--mode rekey|seed] [--archive-checkpoint latest|<sequence>] (default rekey: new lineage, imported accounts disabled, no credentials or sessions restored; seed is deferred HA scope and refused). --archive-checkpoint replays the set's verified log archive to exactly that checkpoint (latest, or a listed checkpoint sequence; times and other sequences are refused, never rounded). The output directory must not exist; its parent must; it receives database.vlite and admin/ in one step. The target file holds the cloud backup policy's target JSON; the emulator shared key falls back to VLITE_CLOUD_BACKUP_SHARED_KEY_FILE. Prints a JSON report; nothing is selected or started. A database literally named cloud-sets or cloud-restore needs a ./ prefix.";

/// Offline cloud recovery commands: JSON report on stdout, `{"error":...}`
/// on stderr. The Azure client is blocking, so it runs off the runtime.
async fn cloud(command: String, args: Vec<OsString>) -> std::process::ExitCode {
    let result = tokio::task::spawn_blocking(move || cloud_command(&command, &args))
        .await
        .unwrap_or_else(|error| {
            Err(RecoveryError {
                code: "internal_error",
                message: format!("the command stopped unexpectedly: {error}"),
                report: None,
            })
        });
    match result {
        Ok(report) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string())
            );
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", error.to_json());
            std::process::ExitCode::from(error.exit_status())
        }
    }
}

fn cloud_command(command: &str, args: &[OsString]) -> Result<serde_json::Value, RecoveryError> {
    let usage = |detail: String| RecoveryError {
        code: "invalid_arguments",
        message: format!("{detail}; {CLOUD_USAGE}"),
        report: None,
    };
    let allowed: &[&str] = if command == "cloud-sets" {
        &["--target-file", "--shared-key-file"]
    } else {
        &[
            "--target-file",
            "--shared-key-file",
            "--set",
            "--output",
            "--admin-username",
            "--admin-password-file",
            "--mode",
            "--archive-checkpoint",
        ]
    };
    let mut values: std::collections::BTreeMap<&str, OsString> = Default::default();
    let mut rest = args.iter().enumerate();
    while let Some((position, flag)) = rest.next() {
        // Never echo an argument: a mistyped value may be a secret.
        let name = flag
            .to_str()
            .and_then(|flag| allowed.iter().find(|allowed| **allowed == flag))
            .ok_or_else(|| {
                usage(format!(
                    "argument {} after {command} is not an option of this command",
                    position + 1
                ))
            })?;
        let (_, value) = rest
            .next()
            .ok_or_else(|| usage(format!("{name} needs a value")))?;
        if values.insert(name, value.clone()).is_some() {
            return Err(usage(format!("{name} is given more than once")));
        }
    }
    let mut take = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(format!("{name} is required")))
    };
    let target_file = PathBuf::from(take("--target-file")?);
    let shared_key_file = take("--shared-key-file").ok().map(PathBuf::from);
    if command == "cloud-sets" {
        return vlite::server::cloud_sets(&target_file, shared_key_file.as_deref());
    }
    let text = |name: &str, value: OsString| {
        value
            .into_string()
            .map_err(|_| usage(format!("{name} must be valid UTF-8")))
    };
    let mode = match take("--mode") {
        Ok(mode) => text("--mode", mode)?
            .parse::<RestoreMode>()
            .map_err(usage)?,
        Err(_) => RestoreMode::Rekey,
    };
    let archive_checkpoint = match take("--archive-checkpoint") {
        Ok(value) => Some(text("--archive-checkpoint", value)?),
        Err(_) => None,
    };
    let request = CloudRestore {
        set_id: text("--set", take("--set")?)?,
        output: PathBuf::from(take("--output")?),
        admin_username: text("--admin-username", take("--admin-username")?)?,
        admin_password_file: PathBuf::from(take("--admin-password-file")?),
        target_file,
        shared_key_file,
        mode,
        archive_checkpoint,
    };
    vlite::server::cloud_restore(&request)
}
