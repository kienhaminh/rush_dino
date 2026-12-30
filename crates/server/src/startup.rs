//! Provider-independent services and core startup recovery.
//!
//! Construct resources before starting workers. Provider refresh only replaces
//! the engine held by RuntimeState; it does not recreate these shared services.
use std::sync::Arc;

use crate::{
    broker::LocalSystemBroker,
    input_request_gate::InputRequestGate,
    mcp_manager::McpManager,
    pending_oauth::PendingOAuthStore,
    provider_runtime::refresh_runtime_from_disk,
    runtime_log_store::RuntimeLogStore,
    runtime_state::{RuntimeConfigPaths, RuntimeState},
    state::{AppState, AppStateConfig},
};
use rushdino_agent::AgentRuntime;
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_security::rate_limit::EndpointLimiters;
use sqlx::SqlitePool;

/// Deliberately not Clone: consuming start makes startup ownership explicit.
/// Construction does not resolve a provider or launch any background task.
pub(crate) struct ServerServices {
    config: Arc<AppConfig>,
    operator: Arc<crate::operator::OperatorIdentity>,
    credentials: Arc<CredentialsConfig>,
    runtime_state: Arc<RuntimeState>,
    runtime_logs: Arc<RuntimeLogStore>,
    input_gate: Arc<InputRequestGate>,
    pending_oauth: Arc<PendingOAuthStore>,
    mcp_manager: Arc<McpManager>,
    egress: Arc<crate::egress::EgressProxy>,
}

impl ServerServices {
    pub(crate) fn new(
        config: Arc<AppConfig>,
        credentials: Arc<CredentialsConfig>,
        paths: RuntimeConfigPaths,
        pool: Arc<SqlitePool>,
        safety: Arc<rushdino_agent::safety::Safety>,
        operator: Arc<crate::operator::OperatorIdentity>,
    ) -> Result<Self> {
        let RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        } = paths;
        let runtime_logs = Arc::new(RuntimeLogStore::new(pool.clone()));
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        let input_gate = InputRequestGate::with_notifier(runtime.commit_notifier());
        #[cfg(feature = "test-support")]
        let test_codex_scratch_in = Arc::new(arc_swap::ArcSwapOption::new(None));
        let config_store = Arc::new(crate::config_store::ConfigStore::new(
            config_path.clone(),
            credentials_path.clone(),
        ));
        let egress = Arc::new(crate::egress::EgressProxy::new(pool.clone()));
        let system_broker = Arc::new(
            LocalSystemBroker::new(input_gate.clone(), runtime.clone())
                .with_config_store(config_store)
                .with_egress(egress.clone())
                .with_codex_images(
                    config_path.clone(),
                    credentials_path.clone(),
                    #[cfg(feature = "test-support")]
                    test_codex_scratch_in.clone(),
                )
                .with_local_clis(crate::local_cli::LocalCliProbe::from_config(
                    &config.local_clis,
                )),
        ) as rushdino_agent::SharedSystemBroker;
        let home_for_storage = config_path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| config.data_dir.clone());
        let blob_store = crate::blob_store::build_blob_store(&config.storage, &home_for_storage)?;
        #[allow(unused_mut)]
        let mut runtime_state = RuntimeState::new(
            config.clone(),
            pool.clone(),
            runtime.clone(),
            system_broker.clone(),
            crate::runtime_state::RuntimeConfigPaths {
                config: config_path,
                credentials: credentials_path,
            },
            safety,
        )
        .with_blob_store(blob_store);
        #[cfg(feature = "test-support")]
        {
            runtime_state.test_codex_scratch_in = test_codex_scratch_in;
        }
        let runtime_state = Arc::new(runtime_state);
        runtime_state.update_redactor(&credentials);

        let pending_oauth = PendingOAuthStore::new();
        let redacting = Arc::downgrade(&runtime_state);
        let mcp_manager = McpManager::new(
            Some(runtime_state.config_store().clone()),
            Some(Arc::new(move |credentials| {
                if let Some(runtime) = redacting.upgrade() {
                    runtime.update_redactor(credentials);
                }
            })),
            Some(system_broker.clone()),
            Some(pool.clone()),
        );
        Ok(Self {
            operator,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            input_gate,
            pending_oauth,
            mcp_manager,
            egress,
        })
    }

    /// Reconcile interrupted runs before restoring approval workers or accepting traffic.
    /// Background dispatch and the dream scheduler require separate activation by the application.
    pub(crate) async fn start(self) -> Result<AppState> {
        let Self {
            operator,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            input_gate,
            pending_oauth,
            mcp_manager,
            egress,
        } = self;
        let hmac_auth = Arc::new(crate::request_auth::HmacAuthState::new(
            crate::request_auth::secret_bytes(credentials.api_secret().ok_or_else(|| {
                rushdino_common::AppError::Validation("no operator API secret".into())
            })?),
        ));
        let runtime_bg = runtime_state.agent_runtime();
        let booted_at = chrono::Utc::now().to_rfc3339();
        rushdino_agent::tasks::TaskStore::new(runtime_state.pool())
            .recover()
            .await?;
        runtime_bg.reconcile_incomplete_runs(&booted_at).await?;
        let reconciled_inbox = rushdino_agent::AgentMessageStore::new(runtime_state.pool())
            .reconcile_interrupted_processing("server restarted before inbox message finished")
            .await?;
        if reconciled_inbox > 0 {
            tracing::info!(
                count = reconciled_inbox,
                "reconciled interrupted processing inbox messages after restart"
            );
        }
        rushdino_agent::conversation::ConversationManager::new(runtime_state.pool())
            .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
            .await?;
        rushdino_agent::fresh_bootstrap::seed_if_fresh(runtime_state.pool().as_ref()).await?;

        let rate_limiters = Some(Arc::new(EndpointLimiters::new()));

        // MCP: McpManager::new() is now instant (reqwest::Client is lazy).
        // The HTTP client is created on first reconcile, which happens after
        // the user configures MCP servers — not unconditionally at startup.
        let servers_bg = config.mcp_servers.clone();

        // Publish provider status before serving; building an engine does not activate
        // its background workers.
        if let Err(err) = refresh_runtime_from_disk(runtime_state.as_ref(), None).await {
            tracing::error!("failed to perform initial runtime refresh: {err}");
        }
        // Retired missions stay refused across a restart.
        rushdino_agent::space_binding::load_retired(runtime_state.pool().as_ref()).await?;
        if let Some(unavailable_error) = runtime_state.status().unavailable_error.clone() {
            let _ = runtime_logs
                .insert(
                    "info",
                    "provider",
                    "provider connection required",
                    Some(serde_json::json!({ "error": unavailable_error })),
                )
                .await;
        }

        let devices = Arc::new(crate::devices::DeviceRegistry::load(runtime_state.pool()).await?);
        let setup_code = std::env::var(crate::devices::SETUP_CODE_ENV).ok();
        devices
            .configure_setup_code(
                std::env::var_os("RAILWAY_SERVICE_ID").is_some(),
                setup_code.as_deref(),
            )
            .await?;

        // The runtime home is the folder of config.toml; the certificate lives beside it.
        let home = runtime_state
            .config_path()
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| config.data_dir.clone());
        let remote = Arc::new(crate::remote::Remote::prepare(&config.remote, &home)?);
        if let Some(host) = remote
            .public_url
            .as_deref()
            .and_then(|url| url::Url::parse(url).ok())
            .and_then(|url| url.host_str().map(str::to_owned))
        {
            crate::egress::set_own_host(&host);
        }

        let state = AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            operator,
            input_gate,
            hmac_auth,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
            devices,
            egress,
            remote,
            client_gateway: runtime_state.client_gateway().clone(),
        });

        let telegram_enabled = crate::workspace_services::enabled_plugin_ids(&state.pool())
            .await?
            .iter()
            .any(|id| id == "telegram");
        state
            .telegram
            .set_plugin_enabled(&state, telegram_enabled)
            .await?;

        // A replacement owns the home lock. Retire the old foreground process's
        // admission lease before serving work. The launcher owns managed leases.
        if state.hosted_update.is_some() {
            sqlx::query("DELETE FROM update_maintenance")
                .execute(state.pool().as_ref())
                .await?;
        }

        // Spawn non-critical startup work under the app worker supervisor.
        let runtime_weak = Arc::downgrade(&runtime_state);
        let mcp_weak = Arc::downgrade(&mcp_manager);
        state
            .workers
            .spawn_cancellable(move |cancel| async move {
                if cancel.is_cancelled() {
                    return;
                }
                let (Some(runtime_state_bg), Some(mcp_manager_bg)) =
                    (runtime_weak.upgrade(), mcp_weak.upgrade())
                else {
                    return;
                };
                if let Some(engine) = runtime_state_bg.engine_opt() {
                    let registry = engine.tool_registry.clone();
                    mcp_manager_bg.reconcile_and_register(&servers_bg, registry);
                    tokio::select! {
                        _ = cancel.cancelled() => {}
                        _ = engine.ensure_app_conversations() => {}
                    }
                }
            })
            .await;

        Ok(state)
    }
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
