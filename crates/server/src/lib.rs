pub mod antigravity_images;
pub mod api_routes;
mod background_choice;
mod chat_broadcast;
#[cfg(target_os = "macos")]
mod codex_app_server;
mod codex_dictation;
mod codex_image_service;
mod codex_images;
mod codex_oauth;
pub mod commands;
pub mod cron_runtime;
mod dream_schedule;
pub mod environments;
mod epoch_retention;
mod host_metrics;
mod idle_activity;
mod idle_compaction;
mod idle_pending_epochs;
#[cfg(target_os = "macos")]
mod image_artifacts;
pub mod input_request_gate;
mod knowledge_graph_bridge;
mod local_cli;
pub mod mcp_manager;
pub mod middleware;
mod oauth_callback;
mod opencode_catalog;
mod openrouter_catalog;
pub mod orchestration;
mod project_store;
mod provider_connections;
mod provider_runtime;
pub mod request_auth;
pub mod routes;
mod run_operations;
mod run_overrides;
mod runtime_log_store;
mod runtime_state;
mod startup;
pub mod state;
pub mod suite_schedules;
mod system_broker;
mod telegram;
mod trace_retention;
mod update_maintenance;
mod usage_pricing;
mod vercel_catalog;
pub mod web_host;
pub mod web_listener;
mod writable_folders;
pub mod ws;

use std::sync::Arc;

use sqlx::SqlitePool;

use std::future::IntoFuture;

use axum::{middleware as axum_middleware, Router};
pub use state::AppState;

/// Runs one dream-scheduler pass. Test harness only: production startup never
/// calls this; it waits on the fixed 60s overnight tick inside `ServerServices::start`.
#[cfg(feature = "test-support")]
pub async fn run_due_dreams_for_tests(
    state: &AppState,
    booted: chrono::DateTime<chrono::Utc>,
) -> rushdino_common::Result<()> {
    dream_schedule::run_due_dreams(state, booted).await
}

/// Runs the production idle-Epoch scan without changing the production timer.
#[cfg(feature = "test-support")]
pub async fn run_pending_epochs_for_tests(
    state: &AppState,
    booted: chrono::DateTime<chrono::Utc>,
) -> rushdino_common::Result<()> {
    idle_pending_epochs::run_once(state.runtime.as_ref(), booted).await
}

#[cfg(all(target_os = "macos", feature = "test-support"))]
pub use codex_images::with_scratch_in_for_tests as with_codex_image_scratch_in_for_tests;
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

use rushdino_common::{asset_sync, db, init, AppConfig, AppError, CredentialsConfig, Result};

use crate::{
    middleware::{body_limit_middleware, cors_layer, rate_limit_middleware},
    provider_runtime::refresh_runtime_from_disk,
    request_auth::auth_middleware,
    runtime_log_store::RuntimeLogStore,
};

/// Build the Axum application router and return initialized state.
pub async fn build_app_with_state(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
) -> Result<(Router, AppState)> {
    let endpoint = (config.host.clone(), config.port);
    build_app_with_endpoint(
        config,
        credentials,
        config_path,
        credentials_path,
        pool,
        endpoint,
        std::convert::identity,
    )
    .await
}

async fn build_app_with_endpoint(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
    endpoint: (String, u16),
    prepare_state: fn(AppState) -> AppState,
) -> Result<(Router, AppState)> {
    rushdino_agent::approval_review::interrupt_pending(&pool).await?;
    rushdino_common::starter_team::ensure_shared_pm(&config.data_dir)?;
    let credentials = request_auth::with_operator_secret(credentials, &credentials_path)?;
    let orchestration = Arc::new(orchestration::OrchestrationService::new(&config, &pool).await?);
    let services = startup::ServerServices::new(
        config.clone(),
        credentials,
        config_path,
        credentials_path,
        pool,
        orchestration,
        endpoint,
    )?;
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

/// Build the Axum application router with all state wired up.
pub async fn build_app(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
) -> Result<Router> {
    let (app, _) =
        build_app_with_state(config, credentials, config_path, credentials_path, pool).await?;
    Ok(app)
}

/// Runs the server on the default home. `api_secret` is the operator secret a launching app hands
/// over (the macOS app's per-launch secret); without it the credentials file's secret is used.
pub async fn run_server(api_secret: Option<String>) -> Result<()> {
    run_server_with_state(api_secret, std::convert::identity).await
}

/// Entry point for the integration-test executable, absent from normal builds.
#[cfg(feature = "test-support")]
pub async fn run_server_for_tests(api_secret: Option<String>) -> Result<()> {
    run_server_with_state(api_secret, AppState::with_relaxed_limits_for_tests).await
}

async fn run_server_with_state(
    api_secret: Option<String>,
    prepare_state: fn(AppState) -> AppState,
) -> Result<()> {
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
        config_path,
        credentials_path,
        pool,
        endpoint,
        prepare_state,
    )
    .await?;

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
        state
            .environments
            .set_shared_port(web_listener.local_addr()?.port());
        Some((web_listener, web_app))
    } else {
        None
    };

    if config.environments.proxy_enabled {
        let proxy_addr = ("127.0.0.1", config.environments.proxy_port);
        match TcpListener::bind(proxy_addr).await {
            Ok(listener) => {
                let port = listener.local_addr()?.port();
                state.environments.set_proxy_port(port);
                tracing::info!("environment proxy listening on http://*.localhost:{port}");
                tokio::spawn(environments::proxy::serve(
                    listener,
                    state.environments.clone(),
                ));
            }
            Err(error) => tracing::warn!(
                %error,
                port = config.environments.proxy_port,
                "environment proxy cannot bind; environments are reachable on their direct ports"
            ),
        }
    }

    let asset_home = init::default_home_dir();
    tokio::spawn(async move {
        if let Err(e) = asset_sync::sync_bundled_assets(&asset_home).await {
            tracing::warn!("asset_sync failed: {e}");
        }
    });

    let idle_epochs = tokio::spawn(idle_pending_epochs::run(state.runtime.clone()));
    let idle_compaction = tokio::spawn(crate::idle_compaction::run(state.runtime.clone()));
    let api = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());
    let serving = async {
        match web {
            Some((web_listener, web_app)) => {
                let web = web_listener::serve(
                    web_listener,
                    web_app,
                    state.environments.clone(),
                    Arc::new(web_host::operator_hosts(&config.web)),
                    shutdown_signal(),
                );
                let (api, ()) = tokio::join!(api.into_future(), web);
                api
            }
            None => api.await,
        }
    };
    let served = tokio::select! {
        result = serving => result,
        _ = async { shutdown_signal().await; tokio::time::sleep(std::time::Duration::from_secs(2)).await; } => Ok(()),
    };
    #[cfg(windows)]
    if std::env::var_os("RUSHDINO_NATIVE_SERVICE").is_some() {
        let marker = init::default_home_dir().join("service/stop-request");
        let _ = tokio::fs::remove_file(marker).await;
    }
    idle_epochs.abort();
    let _ = idle_epochs.await;
    idle_compaction.abort();
    let _ = idle_compaction.await;
    state.environments.stop_all().await;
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

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
            sigterm.recv().await;
        }
    };

    #[cfg(windows)]
    let terminate = async {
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
    #[cfg(not(any(unix, windows)))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
