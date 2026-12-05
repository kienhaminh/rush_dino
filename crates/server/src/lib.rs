mod agent_tools;
mod agent_runtime_view;
mod agent_workspace_service;
#[cfg(feature = "test-support")]
pub mod antigravity_images;
#[cfg(not(feature = "test-support"))]
mod antigravity_images;
pub mod api_routes;
mod attention_service;
mod background_choice;
mod background_workers;
mod broker;
mod capabilities_service;
mod channels;
mod cli_providers;
#[cfg(target_os = "macos")]
mod codex_app_server;
mod codex_dictation;
mod codex_images;
mod codex_oauth;
mod config_service;
mod config_store;
mod conversation_updates;
mod dream_schedule;
mod gateway_catalog;
mod host_metrics;
mod idle_compaction;
#[cfg(target_os = "macos")]
mod image_artifacts;
mod input_guard;
#[cfg(feature = "test-support")]
pub mod input_request_gate;
#[cfg(not(feature = "test-support"))]
mod input_request_gate;
mod local_cli;
mod mcp_manager;
mod metrics_service;
mod middleware;
mod oauth_callback;
mod opencode_catalog;
mod openrouter_catalog;
mod operator;
pub mod parent_lifeline;
mod pending_map;
mod pending_oauth;
mod provider_profiles;
mod provider_runtime;
mod request_auth;
mod routes;
mod run_operations;
mod run_overrides;
mod runtime_log_store;
mod runtime_state;
#[cfg(target_os = "macos")]
mod sidecar_process;
mod spaces;
mod startup;
mod state;
mod system_diagnostics;
mod telegram;
mod trace_retention;
mod update_maintenance;
mod vercel_catalog;
mod workers;

use std::sync::Arc;

use sqlx::SqlitePool;

use std::future::IntoFuture;

use axum::{middleware as axum_middleware, Router};
pub use state::AppState;

/// Runs Dreaming without exposing a production trigger.
#[cfg(feature = "test-support")]
pub async fn run_dream_for_tests(state: &AppState) -> Result<rushdino_agent::dreaming::DreamRun> {
    state
        .engine()?
        .dreamer()
        .await?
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
    middleware::rate_limit_middleware,
    provider_runtime::refresh_runtime_from_disk,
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
    build_app_with_spaces(
        config,
        credentials,
        config_path,
        credentials_path,
        pool,
        Vec::new(),
    )
    .await
}

/// `build_app_with_state` for a build that lists `spaces`.
pub async fn build_app_with_spaces(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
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
        spaces,
    )
    .await
}

async fn build_app_with_endpoint(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    paths: runtime_state::RuntimeConfigPaths,
    pool: Arc<SqlitePool>,
    prepare_state: fn(AppState) -> AppState,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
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
        .with_limits(config.limits.clone()),
    );
    let operator = Arc::new(operator::OperatorIdentity::new(&pool).await?);
    let services =
        startup::ServerServices::new(config.clone(), credentials, paths, pool, safety, operator)?
            .with_spaces(spaces);
    let state = prepare_state(services.start().await?);
    let compression = CompressionLayer::new().compress_when(
        DefaultPredicate::new().and(NotForContentType::new("text/event-stream")),
    );
    let app = api_routes::router(state.clone())
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(compression)
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    Ok((app, state))
}

/// Runs the server on the default home. `api_secret` is the operator secret a launching app hands
/// over (the desktop app's per-launch secret); without it the credentials file's secret is used.
/// `spaces` is the binary's list of Spaces; every binary that opens one home lists the same.
pub async fn run_server(
    api_secret: Option<String>,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
) -> Result<()> {
    run_server_with_state(api_secret, std::convert::identity, |app, _| app, spaces).await
}

/// Entry point for the integration-test executable, absent from normal builds.
#[cfg(feature = "test-support")]
pub async fn run_server_for_tests(
    api_secret: Option<String>,
    prepare_app: fn(Router, AppState) -> Router,
) -> Result<()> {
    run_server_with_state(
        api_secret,
        AppState::with_relaxed_limits_for_tests,
        prepare_app,
        Vec::new(),
    )
    .await
}

async fn run_server_with_state(
    api_secret: Option<String>,
    prepare_state: fn(AppState) -> AppState,
    prepare_app: fn(Router, AppState) -> Router,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
) -> Result<()> {
    let shutdown = ShutdownRequest::install()?;
    init::ensure_rushdino_dir()?;

    let home = init::default_home_dir();
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let config = Arc::new(AppConfig::load_from_path(&config_path)?);
    let mut credentials = CredentialsConfig::load()?;
    if api_secret.is_some() {
        credentials.api_secret = api_secret;
    }
    let credentials = Arc::new(credentials);

    let pool = Arc::new(db::open_and_migrate(&config.db_path).await?);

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
        spaces,
    )
    .await?;

    let app = prepare_app(app, state.clone());
    tracing::info!(
        "rushdino server listening on http://{}",
        listener.local_addr()?
    );

    state.start_background_workers().await?;
    let serving = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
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
}
