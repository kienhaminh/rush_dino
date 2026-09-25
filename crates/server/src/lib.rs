pub mod approval_gate;
pub mod channel_pairing;
mod chat_broadcast;
mod cron_runtime;
pub mod guardrail_broker;
pub mod input_request_gate;
mod knowledge_graph_bridge;
pub mod mcp_manager;
pub mod middleware;
pub mod mobile_gateway;
pub mod orchestration;
mod provider_runtime;
pub mod routes;
mod runtime_log_store;
mod runtime_state;
pub mod secret_vault;
mod startup;
pub mod state;
mod system_broker;
pub mod webchat;
pub mod ws;

use std::sync::Arc;

use sqlx::SqlitePool;

use axum::{
    middleware as axum_middleware,
    routing::{get, patch, post},
    Router,
};
use state::AppState;
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

use rushdino_common::{asset_sync, db, init, AppConfig, AppError, CredentialsConfig, Result};
use rushdino_gateway::{GatewayAdapterCapabilities, GatewayRichDeliveryMode};

use crate::{
    middleware::{
        cors_layer, dashboard_auth_middleware, hmac_auth_middleware, rate_limit_middleware,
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

/// Build the Axum application router with all state wired up.
pub async fn build_app(
    config: Arc<AppConfig>,
    credentials: Arc<CredentialsConfig>,
    config_path: std::path::PathBuf,
    credentials_path: std::path::PathBuf,
    pool: Arc<SqlitePool>,
) -> Result<Router> {
    orchestration::validate_startup(&config, &credentials)?;
    let orchestration = Arc::new(orchestration::OrchestrationService::new(&config, &pool).await?);
    // Recovery ran inside `new`; only then may durable queued Work be dispatched.
    orchestration.start_planning_dispatch();
    orchestration.start_coding_dispatch();
    orchestration.start_recovery();
    let services = startup::ServerServices::new(
        config.clone(),
        credentials,
        config_path,
        credentials_path,
        pool,
        orchestration,
    );
    let state = services.start().await?;
    let app = Router::new()
        .route("/healthz", get(routes::health::healthz))
        .route("/api/orchestration/profiles", get(orchestration::profiles))
        .route("/api/orchestration/status", get(orchestration::status))
        .route(
            "/api/orchestration/connections",
            get(orchestration::get_connections),
        )
        .route(
            "/api/orchestration/connections/:id/probes",
            post(orchestration::probe_connection),
        )
        .route(
            "/api/orchestration/works/:work_id/commands",
            post(orchestration::work_command),
        )
        .route("/api/orchestration/works", post(orchestration::create_work))
        .route(
            "/api/orchestration/works/:work_id",
            get(orchestration::get_work),
        )
        .route(
            "/api/orchestration/works/:work_id/events",
            get(orchestration::work_events),
        )
        .route(
            "/api/orchestration/works/:work_id/artifacts/:artifact_id",
            get(orchestration::work_artifact),
        )
        .route(
            "/api/orchestration/works/:work_id/plan",
            get(orchestration::work_plan),
        )
        .route(
            "/api/orchestration/works/:work_id/commands/:command_id",
            get(orchestration::work_receipt),
        )
        .route(
            "/api/dashboard-auth/status",
            get(routes::dashboard_auth::get_status),
        )
        .route(
            "/api/dashboard-auth/exchange",
            post(routes::dashboard_auth::exchange),
        )
        .route(
            "/api/dashboard-auth/logout",
            post(routes::dashboard_auth::logout),
        )
        .route("/api/chat", post(routes::chat::chat))
        .route("/api/ws/chat", get(ws::ws_chat))
        .route("/api/ag-ui/run", post(routes::ag_ui::run_stream))
        .route(
            "/api/channels/mobile/keys",
            get(routes::mobile_gateway::list_mobile_gateway_keys)
                .post(routes::mobile_gateway::issue_mobile_gateway_key),
        )
        .route(
            "/api/channels/mobile/keys/:id",
            axum::routing::delete(routes::mobile_gateway::revoke_mobile_gateway_key),
        )
        .route(
            "/api/channels/mobile/connect",
            get(routes::mobile_gateway::connect_mobile_gateway),
        )
        .route(
            "/api/channels/mobile/ws",
            get(routes::mobile_gateway::ws_mobile_gateway),
        )
        .route(
            "/api/conversations",
            get(routes::conversations::list_conversations),
        )
        .route(
            "/api/sessions",
            get(routes::sessions::list_sessions).post(routes::sessions::create_session),
        )
        .route(
            "/api/agent-sessions",
            get(routes::sessions::list_agent_sessions),
        )
        .route(
            "/api/sessions/:id",
            get(routes::sessions::get_session).delete(routes::sessions::delete_session),
        )
        .route(
            "/api/sessions/:id/messages",
            post(routes::sessions::send_session_message),
        )
        .route(
            "/api/sessions/:id/reset",
            post(routes::sessions::reset_session),
        )
        .route(
            "/api/sessions/:id/archive",
            post(routes::sessions::archive_session),
        )
        .route(
            "/api/sessions/:id/runs",
            get(routes::runs::list_session_runs),
        )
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
        .route("/api/approvals", get(routes::approval::list_approvals))
        .route(
            "/api/input-requests/:request_id",
            post(routes::input_requests::resolve_input_request),
        )
        .route(
            "/api/channels/:channel/pairing",
            get(routes::channel_pairing::get_channel_pairing),
        )
        .route(
            "/api/channels/:channel/pairing/:request_id/decision",
            post(routes::channel_pairing::resolve_channel_pairing_request),
        )
        .route(
            "/api/channels/:channel/pairing/paired/:sender_id",
            axum::routing::delete(routes::channel_pairing::revoke_paired_sender),
        )
        .route(
            "/api/gateway/summary",
            get(routes::gateway::get_gateway_summary),
        )
        .route(
            "/api/gateway/adapters",
            get(routes::gateway::list_gateway_adapters),
        )
        .route(
            "/api/gateway/sessions",
            get(routes::gateway::list_gateway_sessions),
        )
        .route(
            "/api/gateway/adapters/:channel/restart",
            post(routes::gateway::restart_gateway_adapter),
        )
        .route(
            "/api/gateway/sessions/:id/reset",
            post(routes::gateway::reset_gateway_session),
        )
        .route("/api/files", post(routes::files::mutate_file))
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
            "/api/system/prompt",
            get(routes::soul_memory::get_system_prompt),
        )
        .route(
            "/api/system/tools",
            get(routes::soul_memory::get_registered_tools),
        )
        .route(
            "/api/usage/metrics",
            get(routes::usage_metrics::get_usage_metrics),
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
        .route(
            "/api/agents/:id/runtime",
            get(routes::agents::get_agent_runtime),
        )
        .route(
            "/api/agents/:id/files/:filename",
            patch(routes::agents::update_agent_file),
        )
        .route(
            "/api/agents/:id/health",
            get(routes::agents::get_agent_health),
        )
        .route(
            "/api/agents/:id/health/reset",
            post(routes::agents::reset_agent_health),
        )
        .route(
            "/api/workflows",
            get(routes::workflows::list_workflows).post(routes::workflows::create_workflow),
        )
        .route(
            "/api/workflows/:id",
            get(routes::workflows::get_workflow)
                .patch(routes::workflows::update_workflow)
                .delete(routes::workflows::delete_workflow),
        )
        .route(
            "/api/workflows/:id/runs",
            get(routes::workflows::list_workflow_runs).post(routes::workflows::start_workflow_run),
        )
        .route(
            "/api/workflow-runs/:run_id",
            get(routes::workflows::get_workflow_run),
        )
        .route(
            "/api/conversations/:id",
            get(routes::conversations::get_conversation)
                .delete(routes::conversations::delete_conversation),
        )
        .route(
            "/api/documents/ingest",
            post(routes::documents::ingest_documents),
        )
        // Kanban task board
        .route("/api/kanban/board", get(routes::kanban::get_kanban_board))
        .route("/api/kanban/tasks", get(routes::kanban::list_kanban_tasks))
        .route(
            "/api/kanban/tasks/:id",
            get(routes::kanban::get_kanban_task).delete(routes::kanban::delete_kanban_task),
        )
        .route("/api/kanban/stats", get(routes::kanban::get_kanban_stats))
        .route("/api/messages", get(routes::messages::list_messages))
        .route("/api/graph/search", get(routes::graph::search))
        .route("/api/graph/facts", get(routes::graph::facts))
        .route("/api/graph/node/:id", get(routes::graph::node))
        .route("/api/graph/stats", get(routes::graph::stats))
        .route("/api/graph/backfill", post(routes::graph::backfill))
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
            dashboard_auth_middleware,
        ))
        .layer(axum_middleware::from_fn_with_state(
            state.clone(),
            hmac_auth_middleware,
        ))
        .layer(cors_layer(&config))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    Ok(app)
}

pub async fn run_server() -> Result<()> {
    init::ensure_rushdino_dir()?;

    let home = init::default_home_dir();
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let config = Arc::new(AppConfig::load_and_reconcile()?);
    let credentials = Arc::new(CredentialsConfig::load()?);

    let pool = Arc::new(db::init_pool(&config.db_path).await?);
    db::run_migrations(pool.as_ref()).await?;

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
    if !orchestration::legacy_execution_blocked(&config) {
        tokio::spawn(async move {
            if let Err(e) = asset_sync::sync_bundled_assets(&asset_home).await {
                tracing::warn!("asset_sync failed: {e}");
            }
        });
    }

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

fn gateway_adapter_capabilities(channel_id: &str) -> GatewayAdapterCapabilities {
    match channel_id {
        "telegram" | "discord" | "slack" => GatewayAdapterCapabilities {
            plain_text: true,
            markdown: true,
            code_blocks: true,
            images: GatewayRichDeliveryMode::Native,
            link_buttons: GatewayRichDeliveryMode::Native,
        },
        "webchat" | "mobile" => GatewayAdapterCapabilities {
            plain_text: true,
            markdown: true,
            code_blocks: true,
            images: GatewayRichDeliveryMode::Degraded,
            link_buttons: GatewayRichDeliveryMode::Degraded,
        },
        _ => GatewayAdapterCapabilities::plain_text_only(),
    }
}

fn should_register_gateway_adapter(
    channel_id: &str,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> bool {
    match channel_id {
        "telegram" => {
            config.gateway.telegram.enabled
                && credentials
                    .telegram_bot_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty())
        }
        "discord" => {
            config.gateway.discord.enabled
                && credentials
                    .discord_bot_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty())
        }
        "slack" => {
            config.gateway.slack.enabled
                && credentials
                    .slack_bot_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty())
                && credentials
                    .slack_app_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty())
        }
        "webchat" => config.gateway.webchat.enabled,
        "mobile" => config.gateway.mobile.enabled,
        _ => false,
    }
}

pub async fn refresh_engine_provider(state: &AppState) -> Result<()> {
    // init_optional_services=true: user explicitly triggered a config update,
    // so KgGateway and MCP are connected/reconciled if enabled.
    refresh_runtime_from_disk(
        state.runtime.as_ref(),
        Some(state.mcp_manager.as_ref()),
        true,
    )
    .await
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
    use rushdino_common::CredentialsConfig;

    use super::{resolve_hmac_auth, should_register_gateway_adapter};

    #[test]
    fn telegram_adapter_registration_requires_token_at_startup() {
        let mut config = rushdino_common::AppConfig::default();
        config.gateway.telegram.enabled = true;

        assert!(!should_register_gateway_adapter(
            "telegram",
            &config,
            &CredentialsConfig::default(),
        ));

        assert!(should_register_gateway_adapter(
            "telegram",
            &config,
            &CredentialsConfig {
                telegram_bot_token: Some("123456:abc".to_owned()),
                ..CredentialsConfig::default()
            },
        ));
    }

    #[test]
    fn telegram_adapter_registration_rejects_blank_token() {
        let mut config = rushdino_common::AppConfig::default();
        config.gateway.telegram.enabled = true;

        assert!(!should_register_gateway_adapter(
            "telegram",
            &config,
            &CredentialsConfig {
                telegram_bot_token: Some("   ".to_owned()),
                ..CredentialsConfig::default()
            },
        ));
    }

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
