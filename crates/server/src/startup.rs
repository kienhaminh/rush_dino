//! Provider-independent services and the one-shot legacy startup boundary.
//!
//! Construct resources before starting workers. Provider refresh only replaces
//! the engine held by RuntimeState; it does not recreate these shared services.
use std::{path::PathBuf, sync::Arc};

use crate::{
    approval_gate::ApprovalGate,
    channel_pairing::{ChannelPairingIngressPolicy, ChannelPairingService},
    chat_broadcast::{ChatBroadcastHub, GatewayChatObserver},
    cron_runtime::spawn_cron_runtime,
    gateway_adapter_capabilities,
    input_request_gate::InputRequestGate,
    log_runtime,
    mcp_manager::McpManager,
    mobile_gateway::{MobileGatewayAdapter, MobileGatewayService},
    provider_runtime::refresh_runtime_from_disk,
    resolve_hmac_auth,
    runtime_log_store::RuntimeLogStore,
    runtime_state::RuntimeState,
    secret_vault::SharedSecretVault,
    should_register_gateway_adapter,
    state::{self, AppState, AppStateConfig},
    system_broker::LocalSystemBroker,
    webchat::WebChatAdapter,
};
use rushdino_agent::AgentRuntime;
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_gateway::{Gateway, GatewayStateStore, SessionManager};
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
    gateway_state: Arc<GatewayStateStore>,
    channel_pairing: Arc<ChannelPairingService>,
    mobile_gateway: Arc<MobileGatewayService>,
    dashboard_auth: Arc<rushdino_common::dashboard_auth::DashboardAuthService>,
    gateway_sessions: Arc<SessionManager>,
    webchat: Arc<WebChatAdapter>,
    mobile_gateway_adapter: Arc<MobileGatewayAdapter>,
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

        let gateway_state = Arc::new(GatewayStateStore::new());
        let channel_pairing = Arc::new(ChannelPairingService::new((*pool).clone()));
        let mobile_gateway = Arc::new(MobileGatewayService::new((*pool).clone()));
        let dashboard_auth = Arc::new(rushdino_common::dashboard_auth::DashboardAuthService::new(
            (*pool).clone(),
        ));
        let gateway_sessions = Arc::new(SessionManager::new((*pool).clone()));
        let webchat = Arc::new(WebChatAdapter::new());
        let mobile_gateway_adapter = Arc::new(MobileGatewayAdapter::new());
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
            gateway_state,
            channel_pairing,
            mobile_gateway,
            dashboard_auth,
            gateway_sessions,
            webchat,
            mobile_gateway_adapter,
            guardrail_registry,
            pending_oauth,
            mcp_manager,
        }
    }

    /// Starts legacy workers once for this application. Keep the launch order:
    /// recovery, cron, gateway, optional KG backfill, engine, MCP/session setup.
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
            gateway_state,
            channel_pairing,
            mobile_gateway,
            dashboard_auth,
            gateway_sessions,
            webchat,
            mobile_gateway_adapter,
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

        let ingress_policy = Arc::new(ChannelPairingIngressPolicy::new(
            config_path.clone(),
            channel_pairing.clone(),
            runtime_logs.clone(),
            chat_broadcast.sender(),
        ));
        gateway_state
            .seed_channel(
                "telegram",
                !legacy_blocked && config.gateway.telegram.enabled,
                gateway_adapter_capabilities("telegram"),
            )
            .await;
        gateway_state
            .seed_channel(
                "discord",
                !legacy_blocked && config.gateway.discord.enabled,
                gateway_adapter_capabilities("discord"),
            )
            .await;
        gateway_state
            .seed_channel(
                "slack",
                !legacy_blocked && config.gateway.slack.enabled,
                gateway_adapter_capabilities("slack"),
            )
            .await;
        gateway_state
            .seed_channel(
                "webchat",
                config.gateway.webchat.enabled,
                gateway_adapter_capabilities("webchat"),
            )
            .await;
        gateway_state
            .seed_channel(
                "mobile",
                !legacy_blocked && config.gateway.mobile.enabled,
                gateway_adapter_capabilities("mobile"),
            )
            .await;

        // Build gateway and register all enabled channel adapters.
        let mut gateway = Gateway::new(
            runtime_state.engine_handle(),
            gateway_sessions.clone(),
            gateway_state.clone(),
            Some(Arc::new(GatewayChatObserver::new(chat_broadcast.clone()))),
            Some(ingress_policy),
        );

        // Telegram
        if !legacy_blocked && config.gateway.telegram.enabled {
            if should_register_gateway_adapter("telegram", config.as_ref(), credentials.as_ref()) {
                let token = credentials
                    .telegram_bot_token
                    .as_deref()
                    .expect("telegram token checked by should_register_gateway_adapter");
                gateway.register(rushdino_telegram::TelegramAdapter::new(
                    token.to_owned(),
                    config.clone(),
                ));
                tracing::info!("gateway: telegram adapter registered");
                let _ = log_runtime(
                    &runtime_logs,
                    "info",
                    "gateway.telegram",
                    "telegram adapter registered",
                    None,
                )
                .await;
            } else {
                tracing::warn!("gateway: telegram enabled but token missing");
                gateway_state
                    .reporter("telegram")
                    .degraded("telegram enabled but token missing")
                    .await;
                let _ = log_runtime(
                    &runtime_logs,
                    "warn",
                    "gateway.telegram",
                    "telegram enabled but token missing",
                    None,
                )
                .await;
            }
        }

        // Discord
        if !legacy_blocked && config.gateway.discord.enabled {
            if should_register_gateway_adapter("discord", config.as_ref(), credentials.as_ref()) {
                let token = credentials
                    .discord_bot_token
                    .as_deref()
                    .expect("discord token checked by should_register_gateway_adapter");
                gateway.register(rushdino_discord::DiscordAdapter::new_with_allowlist(
                    token,
                    config.gateway.discord.allowed_user_ids.clone(),
                ));
                tracing::info!("gateway: discord adapter registered");
                let _ = log_runtime(
                    &runtime_logs,
                    "info",
                    "gateway.discord",
                    "discord adapter registered",
                    None,
                )
                .await;
            } else {
                tracing::warn!("gateway: discord enabled but token missing");
                gateway_state
                    .reporter("discord")
                    .degraded("discord enabled but token missing")
                    .await;
                let _ = log_runtime(
                    &runtime_logs,
                    "warn",
                    "gateway.discord",
                    "discord enabled but token missing",
                    None,
                )
                .await;
            }
        }

        // Slack
        if !legacy_blocked && config.gateway.slack.enabled {
            if should_register_gateway_adapter("slack", config.as_ref(), credentials.as_ref()) {
                let bot = credentials
                    .slack_bot_token
                    .as_deref()
                    .expect("slack bot token checked by should_register_gateway_adapter")
                    .to_owned();
                let app = credentials
                    .slack_app_token
                    .as_deref()
                    .expect("slack app token checked by should_register_gateway_adapter")
                    .to_owned();
                gateway.register(rushdino_slack::SlackAdapter::new_with_allowlist(
                    bot,
                    app,
                    config.gateway.slack.allowed_user_ids.clone(),
                ));
                tracing::info!("gateway: slack adapter registered");
                let _ = log_runtime(
                    &runtime_logs,
                    "info",
                    "gateway.slack",
                    "slack adapter registered",
                    None,
                )
                .await;
            } else {
                tracing::warn!("gateway: slack enabled but tokens missing");
                gateway_state
                    .reporter("slack")
                    .degraded("slack enabled but tokens missing")
                    .await;
                let _ = log_runtime(
                    &runtime_logs,
                    "warn",
                    "gateway.slack",
                    "slack enabled but tokens missing",
                    None,
                )
                .await;
            }
        }

        // WebChat (always on — drives the axum WebSocket route)
        if config.gateway.webchat.enabled {
            gateway.register_arc(webchat.clone() as Arc<dyn rushdino_gateway::ChannelAdapter>);
            tracing::info!("gateway: webchat adapter registered");
            let _ = log_runtime(
                &runtime_logs,
                "info",
                "gateway.webchat",
                "webchat adapter registered",
                None,
            )
            .await;
        }

        if !legacy_blocked && config.gateway.mobile.enabled {
            gateway.register_arc(
                mobile_gateway_adapter.clone() as Arc<dyn rushdino_gateway::ChannelAdapter>
            );
            tracing::info!("gateway: mobile adapter registered");
            let _ = log_runtime(
                &runtime_logs,
                "info",
                "gateway.mobile",
                "mobile adapter registered",
                None,
            )
            .await;
        }

        let gateway_control = gateway.start().await?;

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
            .start_graph_dispatch(
                Arc::downgrade(&runtime_state),
                gateway_control.clone(),
                chat_broadcast.sender(),
            )
            .await?;
        Ok(AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            config_path,
            credentials_path,
            webchat,
            gate,
            input_gate,
            gateway_state,
            gateway_sessions,
            gateway_control,
            hmac_auth,
            orchestration,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            chat_broadcast,
            channel_pairing,
            dashboard_auth,
            mobile_gateway,
            mobile_gateway_adapter,
            guardrail_registry,
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
            secret_vault,
        }))
    }
}
