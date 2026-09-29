pub mod antigravity_images;
pub mod approval_gate;
mod chat_broadcast;
mod codex_dictation;
mod codex_image_service;
mod codex_images;
mod codex_oauth;
pub mod coding_agents;
pub mod commands;
pub mod cron_runtime;
mod epoch_retention;
#[cfg(target_os = "macos")]
mod image_artifacts;
pub mod input_request_gate;
mod knowledge_graph_bridge;
pub mod mcp_manager;
pub mod middleware;
pub mod orchestration;
mod provider_runtime;
pub mod routes;
mod runtime_log_store;
mod runtime_state;
pub mod secret_vault;
mod startup;
pub mod state;
pub mod suite_schedules;
mod system_broker;
mod telegram;
mod trace_retention;
mod usage_pricing;
pub mod ws;

use std::sync::Arc;

use sqlx::SqlitePool;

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
        .route("/api/approvals", get(routes::approval::list_approvals))
        .route(
            "/api/input-requests/:request_id",
            post(routes::input_requests::resolve_input_request),
        )
        .route(
            "/api/runs",
            get(routes::runs::list_runs).post(routes::runs::create_run),
        )
        .route("/api/runs/:id", get(routes::runs::get_run))
        .route("/api/runs/:id/abort", post(routes::runs::abort_run))
        .route("/api/runs/:id/wait", get(routes::runs::wait_for_run))
        .route(
            "/api/system/summary",
            get(routes::system::get_system_summary),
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
            "/api/projects/:id/plans",
            get(routes::projects::list_project_plans).post(routes::projects::link_project_plan),
        )
        .route(
            "/api/projects/:id/plans/:plan_id",
            axum::routing::delete(routes::projects::unlink_project_plan),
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
            "/api/projects/:id/pins",
            get(routes::library::list)
                .post(routes::library::pin)
                .delete(routes::library::unpin),
        )
        .route(
            "/api/projects/:id/library/uploads",
            get(routes::library::uploads).post(routes::library::upload),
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
            "/api/projects/:id/pm",
            post(routes::projects::ensure_project_pm),
        )
        .route("/api/plans", get(orchestration::plans_api::list))
        .route("/api/plans/:id", get(orchestration::plans_api::get))
        .route(
            "/api/plans/:id/commands",
            post(orchestration::plans_api::command),
        )
        .route(
            "/api/conversations/:id",
            get(routes::conversations::get_conversation),
        )
        .route(
            "/api/conversations/:id/epoch/refresh",
            post(routes::conversations::refresh_epoch),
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
            "/api/approval/:request_id",
            get(routes::approval::get_approval_status),
        )
        .route(
            "/api/approval/:request_id",
            post(routes::approval::resolve_approval),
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
        // Guardrail management API routes
        .route(
            "/api/agents/:agent_id/guardrail/trust",
            get(routes::guardrail::get_trust_levels).put(routes::guardrail::set_trust_level),
        )
        .route(
            "/api/agents/:agent_id/guardrail/policy",
            get(routes::guardrail::get_policy_rules),
        )
        .route(
            "/api/agents/:agent_id/guardrail/policy/rule",
            post(routes::guardrail::add_policy_rule),
        )
        .route(
            "/api/sessions/:session_id/guardrail/approve",
            post(routes::guardrail::approve_action),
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
    let config = Arc::new(AppConfig::load_and_reconcile()?);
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

    let asset_home = init::default_home_dir();
    tokio::spawn(async move {
        if let Err(e) = asset_sync::sync_bundled_assets(&asset_home).await {
            tracing::warn!("asset_sync failed: {e}");
        }
    });

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| AppError::Agent(format!("server error: {e}")))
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

    #[test]
    fn hmac_auth_enabled_without_secret_returns_err() {
        use rushdino_common::{AppConfig, CredentialsConfig};
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = true;
        let creds = CredentialsConfig {
            api_secret: None,
            ..CredentialsConfig::default()
        };
        let result = resolve_hmac_auth(&config, &creds);
        assert!(
            result.is_err(),
            "must error when hmac_auth_enabled but no secret"
        );
    }

    #[test]
    fn hmac_auth_enabled_with_empty_string_secret_returns_err() {
        use rushdino_common::{AppConfig, CredentialsConfig};
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = true;
        let creds = CredentialsConfig {
            api_secret: Some("".to_owned()),
            ..CredentialsConfig::default()
        };
        let result = resolve_hmac_auth(&config, &creds);
        assert!(result.is_err(), "empty string secret must not be accepted");
    }

    #[test]
    fn hmac_auth_enabled_with_whitespace_secret_returns_err() {
        use rushdino_common::{AppConfig, CredentialsConfig};
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = true;
        let creds = CredentialsConfig {
            api_secret: Some("   ".to_owned()),
            ..CredentialsConfig::default()
        };
        let result = resolve_hmac_auth(&config, &creds);
        assert!(
            result.is_err(),
            "whitespace-only secret must not be accepted"
        );
    }

    #[test]
    fn hmac_auth_enabled_with_secret_returns_some() {
        use rushdino_common::{AppConfig, CredentialsConfig};
        let mut config = AppConfig::default();
        config.security.hmac_auth_enabled = true;
        let creds = CredentialsConfig {
            api_secret: Some("deadbeefdeadbeef".to_owned()),
            ..CredentialsConfig::default()
        };
        let result = resolve_hmac_auth(&config, &creds);
        assert!(result.unwrap().is_some());
    }

    #[test]
    fn hmac_auth_disabled_returns_none() {
        use rushdino_common::{AppConfig, CredentialsConfig};
        let config = AppConfig::default(); // hmac_auth_enabled defaults to false
        let creds = CredentialsConfig::default();
        let result = resolve_hmac_auth(&config, &creds);
        assert!(result.unwrap().is_none());
    }
}
