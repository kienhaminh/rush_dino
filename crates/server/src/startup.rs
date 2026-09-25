//! Provider-independent services and the one-shot legacy startup boundary.
//!
//! Construct resources before starting workers. Provider refresh only replaces
//! the engine held by RuntimeState; it does not recreate these shared services.
use std::{path::PathBuf, sync::Arc};

use crate::{
    approval_gate::ApprovalGate,
    chat_broadcast::ChatBroadcastHub,
    cron_runtime::spawn_cron_runtime,
    input_request_gate::InputRequestGate,
    log_runtime,
    mcp_manager::McpManager,
    provider_runtime::refresh_runtime_from_disk,
    resolve_hmac_auth,
    runtime_log_store::RuntimeLogStore,
    runtime_state::RuntimeState,
    secret_vault::SharedSecretVault,
    state::{self, AppState, AppStateConfig},
    system_broker::LocalSystemBroker,
};
use rushdino_agent::AgentRuntime;
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_security::rate_limit::EndpointLimiters;
use sqlx::SqlitePool;

/// Deliberately not Clone: consuming start makes startup ownership explicit.
/// Construction does not resolve a provider or launch any background task.
pub(crate) struct ServerServices {
    config: Arc<AppConfig>,
    orchestration: Arc<crate::orchestration::OrchestrationService>,
    credentials: Arc<CredentialsConfig>,
    config_path: PathBuf,
    credentials_path: PathBuf,
    runtime_state: Arc<RuntimeState>,
    runtime_logs: Arc<RuntimeLogStore>,
    chat_broadcast: Arc<ChatBroadcastHub>,
    gate: Arc<ApprovalGate>,
    input_gate: Arc<InputRequestGate>,
    secret_vault: SharedSecretVault,
    dashboard_auth: Arc<rushdino_common::dashboard_auth::DashboardAuthService>,
    guardrail_registry: Arc<state::GuardrailRegistry>,
    pending_oauth: Arc<state::PendingOAuthStore>,
    mcp_manager: Arc<McpManager>,
}

impl ServerServices {
    pub(crate) fn new(
        config: Arc<AppConfig>,
        credentials: Arc<CredentialsConfig>,
        config_path: PathBuf,
        credentials_path: PathBuf,
        pool: Arc<SqlitePool>,
        orchestration: Arc<crate::orchestration::OrchestrationService>,
    ) -> Self {
        let legacy_blocked = orchestration.legacy_execution_blocked();
        let chat_broadcast = Arc::new(ChatBroadcastHub::new());
        let runtime_logs = Arc::new(RuntimeLogStore::new(
            pool.clone(),
            Some(chat_broadcast.clone()),
        ));
        let gate = ApprovalGate::new();
        let input_gate = InputRequestGate::new();
        let secret_vault = crate::secret_vault::SecretVault::new();
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        let system_broker = Arc::new(
            LocalSystemBroker::new(
                gate.clone(),
                input_gate.clone(),
                runtime.clone(),
                secret_vault.clone(),
            )
            .with_legacy_execution_blocked(legacy_blocked)
            .with_work(orchestration.clone()),
        ) as rushdino_agent::SharedSystemBroker;
        let runtime_state = Arc::new(RuntimeState::new(
            config.clone(),
            pool.clone(),
            runtime.clone(),
            system_broker.clone(),
            crate::runtime_state::RuntimeConfigPaths {
                config: config_path.clone(),
                credentials: credentials_path.clone(),
            },
            chat_broadcast.sender(),
            orchestration.clone(),
        ));

        let dashboard_auth = Arc::new(rushdino_common::dashboard_auth::DashboardAuthService::new(
            (*pool).clone(),
        ));
        let guardrail_registry = state::GuardrailRegistry::new();
        let pending_oauth = state::PendingOAuthStore::new();
        let mcp_manager = McpManager::new();
        Self {
            orchestration,
            config,
            credentials,
            config_path,
            credentials_path,
            runtime_state,
            runtime_logs,
            chat_broadcast,
            gate,
            input_gate,
            secret_vault,
            dashboard_auth,
            guardrail_registry,
            pending_oauth,
            mcp_manager,
        }
    }

    /// Starts legacy workers once for this application. Keep the launch order:
    /// recovery, cron, optional KG backfill, engine, MCP/session setup.
    /// Recovery remains asynchronous; this does not add a recovery barrier.
    pub(crate) async fn start(self) -> Result<AppState> {
        let Self {
            orchestration,
            config,
            credentials,
            config_path,
            credentials_path,
            runtime_state,
            runtime_logs,
            chat_broadcast,
            gate,
            input_gate,
            secret_vault,
            dashboard_auth,
            guardrail_registry,
            pending_oauth,
            mcp_manager,
        } = self;
        // Fail closed before any legacy worker can start.
        let hmac_auth = resolve_hmac_auth(&config, &credentials)?;
        let legacy_blocked = orchestration.legacy_execution_blocked();
        if !legacy_blocked {
            // Reconcile stale runs in the background so it doesn't block server startup.
            {
                let runtime_bg = runtime_state.agent_runtime();
                tokio::spawn(async move {
                    if let Err(e) = runtime_bg.reconcile_incomplete_runs().await {
                        tracing::warn!("background run reconciliation failed: {e}");
                    }
                });
            }
            spawn_cron_runtime(runtime_state.clone());
        }

        // Always enable rate limiting
        let rate_limiters = Some(Arc::new(EndpointLimiters::new()));

        if !legacy_blocked && config.knowledge_graph.backfill_on_startup {
            if let Some(kg) = runtime_state.knowledge_graph() {
                tokio::spawn(async move {
                    if let Err(err) = kg.run_backfill().await {
                        tracing::warn!("knowledge graph startup backfill failed: {err}");
                    }
                });
            }
        }

        // MCP: McpManager::new() is now instant (reqwest::Client is lazy).
        // The HTTP client is created on first reconcile, which happens after
        // the user configures MCP servers — not unconditionally at startup.
        let servers_bg = config.mcp_servers.clone();

        // Build the engine synchronously so the router is ready to serve accurate status
        // immediately (e.g. /healthz). Optional services (KG, MCP) are skipped on startup;
        // they are activated when the user enables them via config update.
        if let Err(err) = refresh_runtime_from_disk(runtime_state.as_ref(), None, false).await {
            tracing::error!("failed to perform initial runtime refresh: {err}");
        }
        if let Some(unavailable_error) = runtime_state.status().unavailable_error.clone() {
            let _ = log_runtime(
                &runtime_logs,
                "warn",
                "provider",
                "default profile runtime unavailable",
                Some(serde_json::json!({ "error": unavailable_error })),
            )
            .await;
        }

        // Spawn non-critical startup work in the background.
        if !legacy_blocked {
            let runtime_state_bg = runtime_state.clone();
            let mcp_manager_bg = mcp_manager.clone();
            tokio::spawn(async move {
                if let Some(engine) = runtime_state_bg.engine_opt() {
                    let registry = engine.tool_registry.clone();
                    mcp_manager_bg
                        .reconcile_and_register(&servers_bg, registry)
                        .await;
                    engine.ensure_app_conversations().await.ok();
                }
            });
        }

        orchestration
            .start_graph_dispatch(Arc::downgrade(&runtime_state), chat_broadcast.sender())
            .await?;
        Ok(AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            config_path,
            credentials_path,
            gate,
            input_gate,
            hmac_auth,
            orchestration,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            chat_broadcast,
            dashboard_auth,
            guardrail_registry,
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
            secret_vault,
        }))
    }
}
