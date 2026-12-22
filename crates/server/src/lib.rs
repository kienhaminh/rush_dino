mod agent_runtime_view;
mod agent_tools;
mod agent_workspace_service;
#[cfg(feature = "test-support")]
pub mod antigravity_images;
#[cfg(not(feature = "test-support"))]
mod antigravity_images;
pub mod api_routes;
mod attachment_hydrator;
mod attention_service;
#[cfg(feature = "test-support")]
pub mod audio_transcribe;
#[cfg(not(feature = "test-support"))]
mod audio_transcribe;
mod background_choice;
mod background_workers;
pub mod blob_store;
mod broker;
mod browser;
mod capabilities_service;
mod channels;
mod chat_export;
mod cli_providers;
mod cli_setup;
pub mod client_gateway;
mod codex;
#[cfg(target_os = "macos")]
pub(crate) use codex::app_server as codex_app_server;
#[cfg(feature = "test-support")]
pub use codex::dictation as codex_dictation;
#[cfg(not(feature = "test-support"))]
pub(crate) use codex::dictation as codex_dictation;
pub(crate) use codex::images as codex_images;
pub(crate) use rushdino_auth::codex as codex_oauth;
mod config_service;
mod config_store;
mod context_admin;
pub mod context_hub;
mod conversation_updates;
mod devices;
mod dream_schedule;
mod egress;
mod eval_tuning_service;
mod github;
mod host_metrics;
mod housekeeping;
mod idle_compaction;
mod image_artifacts;
mod input_guard;
#[cfg(feature = "test-support")]
pub mod input_request_gate;
#[cfg(not(feature = "test-support"))]
mod input_request_gate;
mod local_cli;
mod mcp_manager;
pub(crate) mod media_extract;
pub(crate) use mcp_manager::connectors as mcp_connectors;
mod metrics_service;
mod middleware;
mod oauth_callback;
mod operator;
pub mod parent_lifeline;
mod pending_map;
mod pending_oauth;
#[cfg(unix)]
mod process_group;
mod provider_catalog;
pub(crate) use provider_catalog::{
    gateway as gateway_catalog, opencode as opencode_catalog, openrouter as openrouter_catalog,
    vercel as vercel_catalog,
};
mod provider_profiles;
mod provider_runtime;
mod question_reply;
mod remote;
mod request_auth;
mod routes;
mod run_operations;
mod run_overrides;
mod runtime_log_store;
mod runtime_state;
mod security_watch;
#[cfg(target_os = "macos")]
mod sidecar_process;
mod spaces;
pub(crate) use spaces::knowledge;
pub(crate) use spaces::knowledge::bundle as knowledge_bundle;
mod startup;
mod state;
pub mod state_transfer;
mod system_diagnostics;
mod task_retention;
pub(crate) use channels::telegram;
mod trace_retention;
mod update_maintenance;
mod uploads;
mod workers;

use std::sync::Arc;

use sqlx::SqlitePool;

use std::future::IntoFuture;
use std::net::SocketAddr;

use axum::{middleware as axum_middleware, Router};
pub use state::AppState;

/// Runs Dreaming without exposing a production trigger.
#[cfg(feature = "test-support")]
pub async fn run_dream_for_tests(state: &AppState) -> Result<rushdino_dreaming::DreamRun> {
    let engine = state.engine()?;
    rushdino_dreaming::Dreamer::from_engine(&engine)
        .run(state.config().dreaming.clone())
        .await
}

use tokio::net::TcpListener;
use tower_http::{
    compression::{
        predicate::{DefaultPredicate, NotForContentType, Predicate},
        CompressionLayer,
    },
    trace::TraceLayer,
};

use rushdino_common::{db, init, AppConfig, AppError, CredentialsConfig, Result};

use crate::{
    middleware::rate_limit_middleware, provider_runtime::refresh_runtime_from_disk,
    request_auth::auth_middleware,
};

/// Build the router and recover core state without activating background workers.
/// Call `AppState::start_background_workers` before serving requests.
pub async fn build_app_with_state(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
) -> Result<(Router, AppState)> {
    build_app_with_endpoint(
        config,
        credentials,
        runtime_state::RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        },
        pool,
        std::convert::identity,
    )
    .await
    .map(|(app, state)| {
        (
            app.layer(axum_middleware::from_fn(remote::mark_api_port)),
            state,
        )
    })
}

async fn build_app_with_endpoint(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    paths: runtime_state::RuntimeConfigPaths,
    pool: Arc<SqlitePool>,
    prepare_state: fn(AppState) -> AppState,
) -> Result<(Router, AppState)> {
    // Memory lives in SQLite: the old Memory files are imported once; a failure leaves them as
    // they were and the next start tries again (docs/features/memory.md, One store).
    match rushdino_agent::memory_import::import_memory_files(&pool, &config.data_dir).await {
        Ok(report) if report.files > 0 => tracing::info!(?report, "imported the old Memory files"),
        Ok(_) => {}
        Err(error) => {
            tracing::warn!(%error, "could not import the old Memory files; retrying on the next start")
        }
    }
    let credentials = request_auth::with_operator_secret(credentials, &paths.credentials)?;
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load(
            (*pool).clone(),
            config.limits.consecutive_failures_before_pause,
        )
        .await?
        .with_limits(config.limits.clone())
        .with_notifications(config.notifications.clone()),
    );
    let operator = Arc::new(operator::OperatorIdentity::new(&pool).await?);
    let services =
        startup::ServerServices::new(config.clone(), credentials, paths, pool, safety, operator)?;
    let state = prepare_state(services.start().await?);
    let compression = CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::new("text/event-stream")));
    let app = api_routes::router()
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(compression)
        .layer(TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<_>| {
            tracing::debug_span!("request", method = %request.method(), path = %request.uri().path())
        }))
        .with_state(state.clone());

    Ok((app, state))
}

/// Serves the remote port of a server from [`build_app_with_state`] on its `[remote]` settings,
/// as `run_server` does; `None` when the remote port is off. The port stops when the sender is
/// dropped or sent to.
#[cfg(feature = "test-support")]
pub async fn serve_remote_port_for_tests(
    state: &AppState,
    app: Router,
) -> Result<Option<(SocketAddr, tokio::sync::oneshot::Sender<()>)>> {
    let Some(bound) = state.remote.bind().await? else {
        return Ok(None);
    };
    let addr = bound.local_addr()?;
    let app = app.layer(axum_middleware::from_fn_with_state(
        state.remote.mode == rushdino_common::config::RemoteMode::Edge,
        remote::mark_remote_port,
    ));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(remote::serve(bound, app, async {
        let _ = stopped.await;
    }));
    Ok(Some((addr, stop)))
}

/// Runs the server on the default home. `api_secret` is the operator secret a launching app hands
/// over (the desktop app's per-launch secret); without it the credentials file's secret is used.
pub async fn run_server(api_secret: Option<String>) -> Result<()> {
    run_server_with_state(api_secret, std::convert::identity, |app, _, _| app).await
}

/// Entry point for the integration-test executable, absent from normal builds.
#[cfg(feature = "test-support")]
pub async fn run_server_for_tests(
    api_secret: Option<String>,
    prepare_app: fn(Router, AppState, SocketAddr) -> Router,
) -> Result<()> {
    run_server_with_state(
        api_secret,
        AppState::with_relaxed_limits_for_tests,
        prepare_app,
    )
    .await
}

async fn run_server_with_state(
    api_secret: Option<String>,
    prepare_state: fn(AppState) -> AppState,
    prepare_app: fn(Router, AppState, SocketAddr) -> Router,
) -> Result<()> {
    let shutdown = ShutdownRequest::install()?;
    let home = init::default_home_dir();
    let _home_lock = rushdino_common::server_lifetime::lock_home(&home)?;
    init::ensure_rushdino_dir_at(&home)?;
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    apply_staged_state(&home, &config_path).await?;
    let config = Arc::new(AppConfig::load_from_path(&config_path)?);
    let pool = Arc::new(db::open_and_migrate(&config.db_path).await?);
    let mut credentials = CredentialsConfig::load()?;
    if api_secret.is_some() {
        credentials.api_secret = api_secret;
    }
    let credentials = Arc::new(credentials);

    // Logs once whether bot shells get the Landlock guard, so a host that blocks it shows.
    #[cfg(target_os = "linux")]
    tokio::task::spawn_blocking(rushdino_security::landlock_guard::available);

    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;

    let (app, state) = build_app_with_endpoint(
        config.clone(),
        credentials,
        runtime_state::RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        },
        pool,
        prepare_state,
    )
    .await?;

    let bound_addr = listener.local_addr()?;
    let remote = state.remote.bind().await?;
    let remote_app = app.clone().layer(axum_middleware::from_fn_with_state(
        state.remote.mode == rushdino_common::config::RemoteMode::Edge,
        remote::mark_remote_port,
    ));
    let app = prepare_app(
        app.layer(axum_middleware::from_fn(remote::mark_api_port)),
        state.clone(),
        bound_addr,
    );
    tracing::info!("rushdino server listening on http://{bound_addr}");

    state.start_background_workers().await?;
    // A host that restarts the server to update it lets running turns finish first.
    let shutdown = shutdown.after_drain(state.clone());
    if let Some(remote) = remote {
        let remote_addr = remote.local_addr()?;
        tracing::info!(
            mode = state.remote.mode.as_str(),
            "rushdino remote port listening on {remote_addr}"
        );
        tokio::spawn(remote::serve(
            remote,
            remote_app,
            shutdown.clone().requested(),
        ));
    }
    let serving = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown.clone().requested())
    .into_future();
    let served = tokio::select! {
        result = serving => result,
        _ = async { shutdown.clone().requested().await; tokio::time::sleep(std::time::Duration::from_secs(2)).await; } => Ok(()),
    };
    #[cfg(windows)]
    if std::env::var_os("RUSHDINO_NATIVE_SERVICE").is_some() {
        let marker = init::default_home_dir().join("service/stop-request");
        let _ = tokio::fs::remove_file(marker).await;
    }
    state.shutdown().await;
    served.map_err(|e| AppError::Agent(format!("server error: {e}")))
}

/// Applies an import or undo staged for this start, before anything opens the database.
async fn apply_staged_state(home: &std::path::Path, config_path: &std::path::Path) -> Result<()> {
    if !home.join(state_transfer::DIR).is_dir() {
        return Ok(());
    }
    let db_path = AppConfig::load_from_path(config_path)?.db_path;
    match state_transfer::apply_pending(home, &db_path).await? {
        state_transfer::ApplyOutcome::Nothing => {}
        state_transfer::ApplyOutcome::Imported { backup } => {
            tracing::info!(%backup, "applied the imported state; the state it replaced is kept")
        }
        state_transfer::ApplyOutcome::Restored { from, backup } => {
            tracing::info!(%from, %backup, "brought back the state from before the last import")
        }
        state_transfer::ApplyOutcome::Failed(error) => {
            tracing::error!(%error, "could not apply the imported state; nothing changed")
        }
    }
    Ok(())
}

/// Set when the server stops to restart itself (an import was staged); the process that ran it
/// starts it again in place.
static RESTART_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The running server's stop request, so the server can stop itself to restart.
static STOP: std::sync::Mutex<Option<Arc<tokio::sync::watch::Sender<bool>>>> =
    std::sync::Mutex::new(None);

/// Whether the server that just stopped asked to be started again.
pub fn restart_requested() -> bool {
    RESTART_REQUESTED.load(std::sync::atomic::Ordering::Acquire)
}

/// Stops the server gracefully and asks its process to start it again.
pub(crate) fn request_restart() {
    RESTART_REQUESTED.store(true, std::sync::atomic::Ordering::Release);
    if let Some(stop) = STOP
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        let _ = stop.send(true);
    }
}

pub async fn refresh_engine_provider(state: &AppState) -> Result<()> {
    refresh_runtime_from_disk(state.runtime.as_ref(), Some(state.mcp_manager.as_ref())).await
}

/// The process's stop request. Its OS signal handlers are registered when it is installed,
/// before the server binds, so a stop that lands while the server is still starting takes
/// the graceful path instead of the default kill. Every listener shares the one request.
#[derive(Clone)]
struct ShutdownRequest(tokio::sync::watch::Receiver<bool>);

impl ShutdownRequest {
    fn install() -> Result<Self> {
        let (requested, receiver) = tokio::sync::watch::channel(false);
        let requested = Arc::new(requested);
        *STOP.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(requested.clone());
        #[cfg(unix)]
        let os_stop = {
            use tokio::signal::unix::{signal, SignalKind};
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            async move {
                tokio::select! {
                    _ = terminate.recv() => {},
                    _ = interrupt.recv() => {},
                }
            }
        };
        #[cfg(windows)]
        let os_stop = async {
            let native_service_stop = async {
                if std::env::var_os("RUSHDINO_NATIVE_SERVICE").is_none() {
                    return std::future::pending::<()>().await;
                }
                let marker = rushdino_common::init::default_home_dir().join("service/stop-request");
                loop {
                    if marker.is_file() {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
            };
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = native_service_stop => {},
            }
        };
        #[cfg(not(any(unix, windows)))]
        let os_stop = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        tokio::spawn(async move {
            tokio::select! {
                _ = os_stop => {},
                _ = parent_lifeline::closed() => {},
            }
            let _ = requested.send(true);
        });
        Ok(Self(receiver))
    }

    async fn requested(mut self) {
        let _ = self.0.wait_for(|requested| *requested).await;
    }

    /// The same stop, answered only once running work has drained
    /// ([`update_maintenance::drain_before_shutdown`]); the listeners keep serving until then.
    fn after_drain(self, state: AppState) -> Self {
        let (drained, receiver) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            self.requested().await;
            update_maintenance::drain_before_shutdown(&state).await;
            let _ = drained.send(true);
        });
        Self(receiver)
    }
}
