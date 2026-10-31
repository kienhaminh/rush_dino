pub mod antigravity_images;
mod api_routes;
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
pub mod routes;
mod run_overrides;
mod runtime_log_store;
mod runtime_state;
mod startup;
pub mod state;
pub mod suite_schedules;
mod system_broker;
mod telegram;
mod trace_retention;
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
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

use rushdino_common::{asset_sync, db, init, AppConfig, AppError, CredentialsConfig, Result};

use crate::{
    middleware::{
        body_limit_middleware, cors_layer, hmac_auth_middleware, rate_limit_middleware,
        HmacAuthState,
    },
    provider_runtime::refresh_runtime_from_disk,
    runtime_log_store::RuntimeLogStore,
};

/// Returns `Ok(Some(state))` when HMAC auth is enabled with a valid secret,
/// `Ok(None)` when auth is disabled, and `Err` when auth is enabled but no
/// secret is configured — fail-closed rather than fail-open.
pub(crate) fn resolve_hmac_auth(
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<Option<Arc<HmacAuthState>>> {
    if !config.security.hmac_auth_enabled {
        return Ok(None);
    }
    let secret = credentials
        .api_secret
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            AppError::Config(Box::new(figment::Error::from(
                "security.hmac_auth_enabled is true but credentials.api_secret is not set; \
                 refusing to start with auth disabled — set api_secret or disable hmac_auth_enabled"
                    .to_owned(),
            )))
        })?;
    let bytes = hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec());
    tracing::info!("security: HMAC-SHA256 authentication enabled");
    Ok(Some(Arc::new(HmacAuthState::new(bytes))))
}

/// Build the Axum application router and return initialized state.
pub async fn build_app_with_state(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
) -> Result<(Router, AppState)> {
    rushdino_common::starter_team::ensure_shared_pm(&config.data_dir)?;
    let orchestration = Arc::new(orchestration::OrchestrationService::new(&config, &pool).await?);
    let services = startup::ServerServices::new(
        config.clone(),
        credentials,
        config_path,
        credentials_path,
        pool,
        orchestration,
    )?;
    let state = services.start().await?;
    let app = api_routes::router()
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            hmac_auth_middleware,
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

pub async fn run_server() -> Result<()> {
    init::ensure_rushdino_dir()?;

    let home = init::default_home_dir();
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let config = Arc::new(AppConfig::load_from_path(&config_path)?);
    let credentials = Arc::new(CredentialsConfig::load()?);

    let pool = Arc::new(db::open_and_migrate(&config.db_path).await?);

    let (app, state) = build_app_with_state(
        config.clone(),
        credentials,
        config_path,
        credentials_path,
        pool,
    )
    .await?;

    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr).await?;
    tracing::info!("rushdino server listening on http://{addr}");

    let web = if config.web.enabled {
        let web_app = web_host::router(app.clone(), &config.web)?;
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

    let api = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());
    let served = match web {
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
    };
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

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_hmac_auth;
    use rushdino_common::{AppConfig, CredentialsConfig};

    #[test]
    fn hmac_auth_needs_a_non_blank_secret_only_when_enabled() {
        for (enabled, secret, expected) in [
            (true, None, None),
            (true, Some(""), None),
            (true, Some("   "), None),
            (true, Some("deadbeefdeadbeef"), Some(true)),
            (false, None, Some(false)),
        ] {
            let mut config = AppConfig::default();
            config.security.hmac_auth_enabled = enabled;
            let creds = CredentialsConfig {
                api_secret: secret.map(str::to_owned),
                ..CredentialsConfig::default()
            };
            let result = resolve_hmac_auth(&config, &creds);
            match expected {
                None => assert!(result.is_err(), "{enabled} {secret:?} must be rejected"),
                Some(some) => assert_eq!(result.unwrap().is_some(), some, "{enabled} {secret:?}"),
            }
        }
    }
}
