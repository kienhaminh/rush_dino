//! Provider-independent services and core startup recovery.
//!
//! Construct resources before starting workers. Provider refresh only replaces
//! the engine held by RuntimeState; it does not recreate these shared services.
use std::sync::Arc;

use crate::{
    input_request_gate::InputRequestGate,
    log_runtime,
    mcp_manager::McpManager,
    provider_runtime::refresh_runtime_from_disk,
    runtime_log_store::RuntimeLogStore,
    runtime_state::{RuntimeConfigPaths, RuntimeState},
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
    operator: Arc<crate::operator::OperatorIdentity>,
    commands: Arc<crate::commands::CommandService>,
    credentials: Arc<CredentialsConfig>,
    runtime_state: Arc<RuntimeState>,
    runtime_logs: Arc<RuntimeLogStore>,
    input_gate: Arc<InputRequestGate>,
    pending_oauth: Arc<state::PendingOAuthStore>,
    mcp_manager: Arc<McpManager>,
    spaces: Vec<Arc<dyn rushdino_space::Space>>,
}

impl ServerServices {
    pub(crate) fn new(
        config: Arc<AppConfig>,
        credentials: Arc<CredentialsConfig>,
        paths: RuntimeConfigPaths,
        pool: Arc<SqlitePool>,
        safety: Arc<rushdino_agent::safety::Safety>,
        operator: Arc<crate::operator::OperatorIdentity>,
        _api_endpoint: (String, u16),
    ) -> Result<Self> {
        let RuntimeConfigPaths {
            config: config_path,
            credentials: credentials_path,
        } = paths;
        let runtime_logs = Arc::new(RuntimeLogStore::new(pool.clone()));
        let input_gate = InputRequestGate::with_durable_store(pool.clone());
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        let commands = Arc::new(crate::commands::CommandService::new(
            crate::commands::RuntimeFacts {
                started_at: chrono::Utc::now().to_rfc3339(),
                listen: format!("{}:{}", config.host, config.port),
                machine_home: config
                    .commands
                    .machine_home
                    .clone()
                    .or_else(dirs::home_dir)
                    .unwrap_or_default(),
                machine_scan_root: config
                    .commands
                    .machine_scan_root
                    .clone()
                    .unwrap_or_else(default_scan_root),
                machine_snapshot_path: config
                    .commands
                    .machine_snapshot_path
                    .clone()
                    .or_else(|| Some(config.data_dir.join("machine-disk-snapshot.json"))),
            },
            crate::provider_runtime::collect_trace_secrets(&credentials),
        )?);
        let system_broker = Arc::new(
            LocalSystemBroker::new(input_gate.clone(), runtime.clone())
                .with_codex_images(config_path.clone(), credentials_path.clone())
                .with_local_clis(crate::local_cli::LocalCliProbe::from_config(
                    &config.local_clis,
                )),
        ) as rushdino_agent::SharedSystemBroker;
        let runtime_state = Arc::new(RuntimeState::new(
            config.clone(),
            pool.clone(),
            runtime.clone(),
            system_broker.clone(),
            crate::runtime_state::RuntimeConfigPaths {
                config: config_path.clone(),
                credentials: credentials_path,
            },
            safety,
        ));
        commands.set_management_runtime(Arc::downgrade(&runtime_state), Arc::downgrade(&operator));

        let pending_oauth = state::PendingOAuthStore::new();
        let mcp_manager = McpManager::new();
        Ok(Self {
            operator,
            commands,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            input_gate,
            pending_oauth,
            mcp_manager,
            spaces: Vec::new(),
        })
    }

    /// The binary's Spaces, installed and switched by `[spaces]` when the services start.
    pub(crate) fn with_spaces(mut self, spaces: Vec<Arc<dyn rushdino_space::Space>>) -> Self {
        self.spaces = spaces;
        self
    }

    /// Reconcile interrupted runs before restoring approval workers or accepting traffic.
    /// Background dispatch and the dream scheduler require separate activation by the application.
    pub(crate) async fn start(self) -> Result<AppState> {
        let Self {
            operator,
            commands,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            input_gate,
            pending_oauth,
            mcp_manager,
            spaces,
        } = self;
        let hmac_auth = Arc::new(crate::request_auth::HmacAuthState::new(
            crate::request_auth::secret_bytes(credentials.api_secret().ok_or_else(|| {
                rushdino_common::AppError::Validation("no operator API secret".into())
            })?),
        ));
        let runtime_bg = runtime_state.agent_runtime();
        let booted_at = chrono::Utc::now().to_rfc3339();
        let checkpoints =
            rushdino_agent::approval_checkpoint::ApprovalCheckpointStore::new(runtime_state.pool());
        for run_id in checkpoints.abandoned_claims().await? {
            runtime_bg
                .mark_failed(
                    &run_id,
                    "server restarted after an approval was claimed; its outcome is unknown",
                )
                .await?;
        }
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
        if let Err(error) =
            rushdino_agent::shell_inflight::surface_unknown(runtime_state.pool()).await
        {
            tracing::warn!(%error, "interrupted shells were not surfaced");
        }
        crate::trace_retention::spawn_trace_retention(runtime_state.clone());

        let rate_limiters = Some(Arc::new(EndpointLimiters::new()));

        // MCP: McpManager::new() is now instant (reqwest::Client is lazy).
        // The HTTP client is created on first reconcile, which happens after
        // the user configures MCP servers — not unconditionally at startup.
        let servers_bg = config.mcp_servers.clone();

        let spaces_dir = config.data_dir.join("spaces");
        rushdino_space::sync_bundled_space_packages(&spaces_dir)?;
        let mut all_spaces = spaces;
        for pkg in rushdino_space::load_packages_from_dir(&spaces_dir)? {
            if all_spaces.iter().all(|existing| existing.id() != pkg.id()) {
                all_spaces.push(pkg);
            }
        }
        let space_host = Arc::new(
            crate::spaces::SpaceHost::new_with_packages_dir(
                (*runtime_state.pool()).clone(),
                &config.db_path,
                all_spaces,
                Some(spaces_dir),
            )
            .await?,
        );
        space_host.set_op_tool_context(crate::agent_tools::SpaceOpToolContext {
            pool: runtime_state.pool(),
            runtime: runtime_state.agent_runtime(),
            background_processes: runtime_state.background_processes().clone(),
            data_dir: config.data_dir.clone(),
        });
        space_host.switch(&config.spaces.enabled, None).await;
        runtime_state.set_spaces(space_host);

        // Publish provider status before serving; building an engine does not activate
        // its background workers.
        if let Err(err) = refresh_runtime_from_disk(runtime_state.as_ref(), None).await {
            tracing::error!("failed to perform initial runtime refresh: {err}");
        }
        // Retired missions stay refused across a restart.
        rushdino_agent::mission_folders::load_retired(runtime_state.pool().as_ref()).await?;
        if let Some(engine) = runtime_state.engine_opt() {
            let store = rushdino_agent::approval_checkpoint::ApprovalCheckpointStore::new(
                runtime_state.pool(),
            );
            let mut providers = std::collections::HashMap::new();
            for (run_id, _, _) in store.resumable().await? {
                let run = engine.get_run(&run_id).await?;
                if let Some(profile) = run.fallback_profile_id.as_deref() {
                    let resolved = crate::run_overrides::resolve_profile_override(
                        config.as_ref(),
                        runtime_state.credentials_path(),
                        profile,
                        Some(&run.model),
                        None,
                    )
                    .await;
                    let provider = resolved
                        .and_then(|resolved| {
                            if resolved.provider_name.as_deref() != Some(run.provider.as_str()) {
                                return Err(rushdino_common::AppError::Validation(
                                    "saved provider profile changed kind".into(),
                                ));
                            }
                            resolved.provider.ok_or_else(|| {
                                rushdino_common::AppError::Validation(
                                    "saved provider is unavailable".into(),
                                )
                            })
                        })
                        .map_err(|error| error.to_string());
                    providers.insert(run_id, provider);
                }
            }
            engine.recover_shell_approvals(providers).await?;
        }
        if let Some(unavailable_error) = runtime_state.status().unavailable_error.clone() {
            let _ = log_runtime(
                &runtime_logs,
                "info",
                "provider",
                "provider connection required",
                Some(serde_json::json!({ "error": unavailable_error })),
            )
            .await;
        }

        // Spawn non-critical startup work in the background.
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

        let state = AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            operator,
            input_gate,
            hmac_auth,
            commands,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
        });
        crate::openrouter_catalog::spawn_sync(&state.openrouter_catalog, state.config_path.clone());
        crate::opencode_catalog::spawn_sync(state.clone());
        crate::metrics_service::subscriptions::spawn_refresh(
            state.clone(),
            crate::metrics_service::subscriptions::REFRESH_EVERY,
        );
        Ok(state)
    }
}

fn default_scan_root() -> std::path::PathBuf {
    let data = std::path::Path::new("/System/Volumes/Data");
    if data.is_dir() {
        data.to_path_buf()
    } else {
        "/".into()
    }
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
