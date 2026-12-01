pub mod agent_tools;
mod agent_workspace_service;
pub mod antigravity_images;
pub mod api_routes;
mod attention_service;
mod background_choice;
mod background_workers;
pub mod capabilities_service;
pub mod channels;
#[cfg(target_os = "macos")]
mod codex_app_server;
mod codex_dictation;
mod codex_image_service;
mod codex_images;
mod codex_oauth;
pub mod commands;
mod conversation_updates;
mod dream_schedule;
mod host_metrics;
mod idle_compaction;
#[cfg(target_os = "macos")]
mod image_artifacts;
pub mod input_request_gate;
mod local_cli;
pub mod mcp_manager;
pub mod memory_notes_service;
pub mod metrics_service;
pub mod middleware;
mod oauth_callback;
mod opencode_catalog;
mod openrouter_catalog;
pub mod operator;
pub mod parent_lifeline;
mod provider_connections;
mod provider_profiles;
mod provider_runtime;
pub mod request_auth;
pub mod routes;
mod run_operations;
mod run_overrides;
mod runtime_log_store;
mod runtime_state;
pub mod spaces;
mod startup;
pub mod state;
mod system_broker;
pub mod telegram;
mod trace_retention;
mod update_maintenance;
mod usage_pricing;
mod vercel_catalog;
pub mod web_host;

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
        .run(
            rushdino_agent::dreaming::DreamScope::Global,
            state.config().dreaming.clone(),
        )
        .await
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
pub use codex_images::with_scratch_in_for_tests as with_codex_image_scratch_in_for_tests;
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

use rushdino_common::{db, init, AppConfig, AppError, CredentialsConfig, Result};

use crate::{
    middleware::{body_limit_middleware, cors_layer, rate_limit_middleware},
    provider_runtime::refresh_runtime_from_disk,
    request_auth::auth_middleware,
    runtime_log_store::RuntimeLogStore,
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
    let endpoint = (config.host.clone(), config.port);
    build_app_with_endpoint(
        config,
        credentials,
        runtime_state::RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        },
        pool,
        endpoint,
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
    endpoint: (String, u16),
    prepare_state: fn(AppState) -> AppState,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
) -> Result<(Router, AppState)> {
    rushdino_agent::approval_review::interrupt_pending(&pool).await?;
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
    let services = startup::ServerServices::new(
        config.clone(),
        credentials,
        paths,
        pool,
        safety,
        operator,
        endpoint,
    )?
    .with_spaces(spaces);
    let state = prepare_state(services.start().await?);
    let app = api_routes::router()
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(axum_middleware::from_fn(body_limit_middleware))
        .layer(cors_layer(&config))
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    Ok((app, state))
}

/// Runs the server on the default home. `api_secret` is the operator secret a launching app hands
/// over (the macOS app's per-launch secret); without it the credentials file's secret is used.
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
    let endpoint = (config.host.clone(), listener.local_addr()?.port());

    let (app, state) = build_app_with_endpoint(
        config.clone(),
        credentials,
        runtime_state::RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        },
        pool,
        endpoint,
        prepare_state,
        spaces,
    )
    .await?;

    let app = prepare_app(app, state.clone());
    tracing::info!(
        "rushdino server listening on http://{}",
        listener.local_addr()?
    );

    let web = if config.web.enabled {
        let web_app = web_host::router(app.clone(), &config.web, state.browser_sessions.clone())?;
        let web_addr = format!("{}:{}", config.web.host, config.web.port);
        let web_listener = TcpListener::bind(&web_addr).await?;
        if config.web.assets_dir.is_none() && !web_host::has_embedded_assets() {
            tracing::warn!(
                "web.enabled is set but this build embeds no frontend; set web.assets_dir"
            );
        }
        tracing::info!("browser workspace listening on http://{web_addr}");
        Some((web_listener, web_app))
    } else {
        None
    };

    state.start_background_workers().await?;
    let idle_compaction = tokio::spawn(crate::idle_compaction::run(state.runtime.clone()));
    let api = axum::serve(listener, app).with_graceful_shutdown(shutdown.clone().requested());
    let serving = async {
        match web {
            Some((web_listener, web_app)) => {
                let web = axum::serve(web_listener, web_app)
                    .with_graceful_shutdown(shutdown.clone().requested())
                    .into_future();
                let (api, web) = tokio::join!(api.into_future(), web);
                if let Err(error) = web {
                    tracing::warn!(%error, "web listener ended");
                }
                api
            }
            None => api.await,
        }
    };
    let served = tokio::select! {
        result = serving => result,
        _ = async { shutdown.clone().requested().await; tokio::time::sleep(std::time::Duration::from_secs(2)).await; } => Ok(()),
    };
    #[cfg(windows)]
    if std::env::var_os("RUSHDINO_NATIVE_SERVICE").is_some() {
        let marker = init::default_home_dir().join("service/stop-request");
        let _ = tokio::fs::remove_file(marker).await;
    }
    idle_compaction.abort();
    let _ = idle_compaction.await;
    state.telegram.shutdown().await;
    state.runtime.background_processes().shutdown().await;
    served.map_err(|e| AppError::Agent(format!("server error: {e}")))
}

async fn log_runtime(
    store: &RuntimeLogStore,
    level: &str,
    target: &str,
    message: &str,
    fields: Option<serde_json::Value>,
) -> Result<()> {
    store.insert(level, target, message, fields).await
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
