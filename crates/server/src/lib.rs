pub mod antigravity_images;
mod background_choice;
mod chat_broadcast;
#[cfg(target_os = "macos")]
mod codex_app_server;
mod codex_dictation;
mod codex_image_service;
mod codex_images;
mod codex_oauth;
pub mod coding_agents;
pub mod commands;
pub mod cron_runtime;
mod epoch_retention;
mod host_metrics;
#[cfg(target_os = "macos")]
mod image_artifacts;
pub mod input_request_gate;
mod knowledge_graph_bridge;
pub mod mcp_manager;
pub mod middleware;
mod openrouter_catalog;
pub mod orchestration;
mod project_store;
mod provider_runtime;
pub mod routes;
mod runtime_log_store;
mod runtime_state;
mod startup;
pub mod state;
pub mod suite_schedules;
mod system_broker;
mod telegram;
mod trace_retention;
mod usage_pricing;
pub mod web_host;
pub mod ws;

use std::sync::Arc;

use sqlx::SqlitePool;

use std::future::IntoFuture;

use axum::{
    middleware as axum_middleware,
    routing::{get, patch, post},
    Router,
};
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
    let app = Router::new()
        .route("/healthz", get(routes::health::healthz))
        .route("/api/commands/v1/catalog", get(commands::http::list))
        .route(
            "/api/commands/v1/catalog/:command_id",
            get(commands::http::describe),
        )
        .route("/api/commands/v1/invoke", post(commands::http::invoke))
        .route("/api/commands/v1/tasks", post(commands::http::tasks))
        .route(
            "/api/commands/v1/receipts/:request_id",
            get(commands::http::receipt),
        )
        .route(
            "/api/commands/v1/tasks/:task_id/events",
            get(commands::http::task_events),
        )
        .route(
            "/api/commands/v1/tasks/:task_id/executions/:execution_id",
            get(commands::http::task_execution),
        )
        .route(
            "/api/commands/v1/tasks/:task_id/artifacts/:artifact_id",
            get(commands::http::task_artifact),
        )
        .route("/api/chat", post(routes::chat::chat))
        .route("/api/ws/chat", get(ws::ws_chat))
        .route("/api/ws/dictation", get(routes::dictation::socket))
        .route("/api/dictation/client", get(routes::dictation::client))
        .route(
            "/api/dictation/capabilities",
            get(routes::dictation::capabilities),
        )
        .route(
            "/api/conversations",
            get(routes::conversations::list_conversations)
                .post(routes::conversations::create_conversation),
        )
        .route("/api/sessions", get(routes::sessions::list_sessions))
        .route(
            "/api/agent-sessions",
            get(routes::sessions::list_agent_sessions),
        )
        .route("/api/sessions/:id", get(routes::sessions::get_session))
        .route(
            "/api/sessions/:id/reset",
            post(routes::sessions::reset_session),
        )
        .route(
            "/api/sessions/:id/runs",
            get(routes::runs::list_session_runs),
        )
        .route("/api/limits/today", get(routes::limits::today))
        .route(
            "/api/cron",
            get(routes::cron::list_cron_jobs).post(routes::cron::create_cron_job),
        )
        .route(
            "/api/cron/:id",
            get(routes::cron::get_cron_job)
                .patch(routes::cron::update_cron_job)
                .delete(routes::cron::delete_cron_job),
        )
        .route("/api/cron/:id/pause", post(routes::cron::pause_cron_job))
        .route("/api/cron/:id/resume", post(routes::cron::resume_cron_job))
        .route("/api/cron/:id/run", post(routes::cron::run_cron_job))
        .route("/api/cron/:id/runs", get(routes::cron::list_cron_runs))
        .route("/api/logs", get(routes::logs::get_logs))
        .route("/api/metrics", get(routes::metrics::get_metrics))
        .route(
            "/api/metrics/prompt-cache",
            get(routes::metrics_prompt_cache::get_prompt_cache),
        )
        .route(
            "/api/metrics/compare",
            get(routes::metrics_compare::compare),
        )
        .route(
            "/api/metrics/bottlenecks",
            get(routes::metrics_bottlenecks::bottlenecks),
        )
        .route(
            "/api/coding-agents",
            get(routes::coding_agents::list_coding_agents),
        )
        .route(
            "/api/input-requests",
            get(routes::input_requests::list_input_requests),
        )
        .route(
            "/api/input-requests/:request_id",
            post(routes::input_requests::resolve_input_request),
        )
        .route(
            "/api/runs",
            get(routes::runs::list_runs).post(routes::runs::create_run),
        )
        .route(
            "/api/background-runs",
            get(routes::background_runs::list_background_runs)
                .post(routes::background_runs::create_background_run),
        )
        .route("/api/runs/:id", get(routes::runs::get_run))
        .route("/api/runs/:id/abort", post(routes::runs::abort_run))
        .route("/api/runs/:id/wait", get(routes::runs::wait_for_run))
        .route(
            "/api/system/summary",
            get(routes::system::get_system_summary),
        )
        .route(
            "/api/system/host-metrics",
            get(routes::system::get_host_metrics),
        )
        .route("/api/system/doctor", get(routes::system::get_doctor_report))
        .route(
            "/api/system/kill-switch",
            get(routes::kill_switch::get_kill_switch).post(routes::kill_switch::set_kill_switch),
        )
        .route(
            "/api/system/thinking-level",
            patch(routes::system::patch_thinking_level),
        )
        .route(
            "/api/system/soul-memory",
            get(routes::soul_memory::get_soul_memory_state),
        )
        .route(
            "/api/system/soul-memory/file",
            patch(routes::soul_memory::patch_core_file),
        )
        .route(
            "/api/system/soul-memory/daily/:date",
            axum::routing::put(routes::soul_memory::put_daily_memory_file),
        )
        .route(
            "/api/system/prompt",
            get(routes::soul_memory::get_system_prompt),
        )
        .route(
            "/api/system/tools",
            get(routes::soul_memory::get_registered_tools),
        )
        .route(
            "/api/agents",
            get(routes::agents::list_agents).post(routes::agent_team::persist_agent),
        )
        .route(
            "/api/team-activity",
            get(routes::team_activity::list_team_activity),
        )
        .route(
            "/api/team-activity/:id",
            get(routes::team_activity::get_team_activity_message),
        )
        .route(
            "/api/agents/progress",
            get(routes::agent_progress::get_agent_progress),
        )
        .route(
            "/api/agents/:id",
            axum::routing::delete(routes::agents::delete_agent),
        )
        .route(
            "/api/agents/:id/assign",
            post(routes::agent_team::assign_agent_work),
        )
        .route(
            "/api/agents/:id/handoff",
            post(routes::agent_team::handoff_agent_work),
        )
        .route("/api/agents/:id/resume", post(routes::agents::resume_agent))
        .route(
            "/api/agents/:id/avatar.lottie.json",
            get(routes::agents::get_agent_avatar),
        )
        .route(
            "/api/agents/:id/runtime",
            get(routes::agents::get_agent_runtime),
        )
        .route(
            "/api/agents/:id/files/:filename",
            patch(routes::agents::update_agent_file),
        )
        .route(
            "/api/projects",
            get(routes::projects::list_projects).post(routes::projects::create_project),
        )
        .route(
            "/api/projects/:id",
            get(routes::projects::get_project)
                .patch(routes::projects::update_project)
                .delete(routes::projects::delete_project),
        )
        .route(
            "/api/projects/:id/workflows",
            get(routes::projects::list_project_workflows)
                .post(routes::projects::link_project_workflow),
        )
        .route(
            "/api/projects/:id/workflows/:workflow_id",
            axum::routing::delete(routes::projects::unlink_project_workflow),
        )
        .route(
            "/api/projects/:id/folders",
            get(routes::projects::list_project_folders).post(routes::projects::add_project_folder),
        )
        .route(
            "/api/projects/:id/folders/:folder_id",
            axum::routing::delete(routes::projects::delete_project_folder),
        )
        .route(
            "/api/projects/:id/library/uploads",
            get(routes::library::uploads).post(routes::library::upload),
        )
        .route(
            "/api/projects/:id/library/uploads/:name/text",
            get(routes::library::upload_text),
        )
        .route(
            "/api/projects/:id/library/documents",
            get(routes::library::documents),
        )
        .route(
            "/api/projects/:id/library/documents/text",
            get(routes::library::document_text),
        )
        .route(
            "/api/learning-lessons",
            get(routes::learning_reviews::lessons).post(routes::learning_reviews::approve_lesson),
        )
        .route(
            "/api/learning-lessons/:id",
            axum::routing::delete(routes::learning_reviews::revoke_lesson),
        )
        .route(
            "/api/learning-reviews",
            get(routes::learning_reviews::list_system)
                .post(routes::learning_reviews::analyze_system),
        )
        .route(
            "/api/projects/:id/learning-reviews",
            get(routes::learning_reviews::list).post(routes::learning_reviews::analyze),
        )
        .route("/api/projects/:id/specs", get(routes::specs::list))
        .route("/api/projects/:id/specs/:slug", get(routes::specs::get))
        .route(
            "/api/projects/:id/specs/:slug/revisions/:revision/decision",
            post(routes::specs::decide),
        )
        .route(
            "/api/projects/:id/specs/:slug/retire",
            post(routes::specs::retire),
        )
        .route(
            "/api/projects/:id/specs/:slug/reinstate",
            post(routes::specs::reinstate),
        )
        .route(
            "/api/projects/:id/conversations",
            get(routes::projects::list_project_conversations),
        )
        .route(
            "/api/workflow-templates",
            get(orchestration::workflows_api::templates_list),
        )
        .route(
            "/api/workflow-templates/commands",
            post(orchestration::workflows_api::template_command),
        )
        .route("/api/workflows", get(orchestration::workflows_api::list))
        .route(
            "/api/workflows/:id",
            get(orchestration::workflows_api::get).delete(orchestration::workflows_api::delete),
        )
        .route(
            "/api/workflows/:id/commands",
            post(orchestration::workflows_api::command),
        )
        .route(
            "/api/conversations/:id",
            get(routes::conversations::get_conversation),
        )
        .route("/api/epochs", get(routes::epochs::list_epochs))
        .route(
            "/api/epochs/retention",
            get(routes::epoch_retention::preview).post(routes::epoch_retention::cleanup),
        )
        .route("/api/epochs/:a/diff/:b", get(routes::epochs::diff_epochs))
        .route(
            "/api/experiments",
            get(routes::experiments::list_experiments).post(routes::experiments::create_experiment),
        )
        .route(
            "/api/experiments/:id",
            get(routes::experiments::get_experiment),
        )
        .route(
            "/api/experiments/:id/archive",
            post(routes::experiments::archive_experiment),
        )
        .route(
            "/api/experiments/:id/variants",
            post(routes::experiments::create_variant),
        )
        .route(
            "/api/experiments/:id/variants/:variant_id",
            axum::routing::put(routes::experiments::update_variant),
        )
        .route(
            "/api/experiments/:id/variants/:variant_id/archive",
            post(routes::experiments::archive_variant),
        )
        .route(
            "/api/experiments/:id/stop",
            post(routes::experiments::stop_trials),
        )
        .route(
            "/api/experiments/:id/trials",
            post(routes::trials::run_trials),
        )
        .route(
            "/api/experiments/:id/inputs/:input_id",
            get(routes::trials::get_input_trials),
        )
        .route(
            "/api/experiments/:id/trials/:trial_id/diff",
            get(routes::trials::get_trial_diff),
        )
        .route(
            "/api/experiments/:id/trials/:trial_id/apply",
            post(routes::trials::apply_trial),
        )
        .route(
            "/api/experiments/:id/results",
            get(routes::trial_results::get_results),
        )
        .route(
            "/api/experiments/:id/inputs/:input_id/verdict",
            axum::routing::put(routes::trial_results::put_verdict),
        )
        .route(
            "/api/experiments/:id/inputs/:input_id/judgements",
            post(routes::trial_results::judge_input),
        )
        .route(
            "/api/experiments/:id/variants/:variant_id/promote",
            post(routes::promotions::promote_variant),
        )
        .route("/api/promotions", get(routes::promotions::list_promotions))
        .route(
            "/api/promotions/:id",
            get(routes::promotions::get_promotion),
        )
        .route(
            "/api/promotions/:id/approve",
            post(routes::promotions::approve_promotion),
        )
        .route(
            "/api/promotions/:id/reject",
            post(routes::promotions::reject_promotion),
        )
        .route(
            "/api/promotions/:id/revert",
            post(routes::promotions::revert_promotion),
        )
        .route(
            "/api/experiments/:id/suite-runs",
            post(routes::suites::run_suite),
        )
        .route(
            "/api/suites",
            get(routes::suites::list_suites).post(routes::suites::create_suite),
        )
        .route("/api/suites/:id", get(routes::suites::get_suite))
        .route(
            "/api/suites/:id/versions",
            post(routes::suites::add_version),
        )
        .route(
            "/api/suites/:id/versions/:version/fixtures",
            get(routes::suites::get_web_fixtures),
        )
        .route(
            "/api/suites/:id/archive",
            post(routes::suites::archive_suite),
        )
        .route(
            "/api/suites/:id/schedules",
            post(routes::suites::create_schedule),
        )
        .route(
            "/api/suite-schedules/:id",
            axum::routing::put(routes::suites::update_schedule),
        )
        .route(
            "/api/suite-runs/:run_id",
            get(routes::suites::get_suite_run),
        )
        .route("/api/traces", get(routes::traces::list_traces))
        .route("/api/traces/:trace_id", get(routes::traces::get_trace))
        .route("/api/graph/facts", get(routes::graph::facts))
        .route(
            "/api/graph/facts/:id",
            axum::routing::delete(routes::graph::delete_fact),
        )
        .route(
            "/api/config",
            get(routes::config::get_config).patch(routes::config::patch_config),
        )
        .route(
            "/api/credentials",
            get(routes::config::get_credentials).patch(routes::config::patch_credentials),
        )
        .route(
            "/api/profiles",
            get(routes::providers::list_profiles).post(routes::providers::create_profile),
        )
        .route(
            "/api/skills",
            get(routes::skills::list_skills).post(routes::skills::upsert_skill),
        )
        .route("/api/skill-catalog", get(routes::skills::skill_catalog))
        .route(
            "/api/skills/:name",
            axum::routing::delete(routes::skills::delete_skill),
        )
        .route("/api/mcp/status", get(routes::mcp::get_mcp_status))
        .route("/api/telegram/status", get(telegram::status))
        .route(
            "/api/channels/telegram/metrics",
            get(telegram::metrics::get_metrics),
        )
        .route(
            "/api/telegram/pairing",
            get(telegram::pairing::get_pairing)
                .post(telegram::pairing::create_pairing)
                .delete(telegram::pairing::cancel_pairing),
        )
        .route(
            "/api/telegram/pairing/users/:user_id",
            axum::routing::delete(telegram::pairing::revoke_user),
        )
        .route(
            "/api/profiles/:id",
            axum::routing::put(routes::providers::update_profile)
                .delete(routes::providers::delete_profile),
        )
        .route(
            "/api/providers/:profile_id/models",
            get(routes::providers::list_provider_models),
        )
        .route(
            "/api/providers/:profile_id/verify",
            get(routes::providers::verify_provider_connection),
        )
        .route(
            "/api/providers/:profile_id/connect-oauth/start",
            post(routes::providers::connect_profile_oauth_start),
        )
        .route(
            "/api/providers/:profile_id/connect-oauth/complete",
            post(routes::providers::connect_profile_oauth_complete),
        )
        .route(
            "/api/providers/openrouter/connect/start",
            post(routes::openrouter_oauth::connect_start),
        )
        .route(
            "/api/providers/openrouter/connect/complete",
            post(routes::openrouter_oauth::connect_complete),
        )
        .route(
            "/api/providers/openrouter/connect/cancel",
            post(routes::openrouter_oauth::connect_cancel),
        )
        // Version update API
        .route("/api/version/check", get(routes::version::check_version))
        .route(
            "/api/version/upgrade",
            post(routes::version::trigger_upgrade),
        )
        .route(
            "/api/version/restart",
            post(routes::version::trigger_restart),
        )
        .route("/api/version/skip", post(routes::version::skip_version))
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

    let app = build_app(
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
        Some((web_listener, web_app))
    } else {
        None
    };

    let asset_home = init::default_home_dir();
    tokio::spawn(async move {
        if let Err(e) = asset_sync::sync_bundled_assets(&asset_home).await {
            tracing::warn!("asset_sync failed: {e}");
        }
    });

    let api = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());
    let served = match web {
        Some((web_listener, web_app)) => {
            let web = axum::serve(web_listener, web_app).with_graceful_shutdown(shutdown_signal());
            tokio::try_join!(api.into_future(), web.into_future()).map(|_| ())
        }
        None => api.await,
    };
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
