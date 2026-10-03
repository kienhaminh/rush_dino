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
    commands: Arc<crate::commands::CommandService>,
    credentials: Arc<CredentialsConfig>,
    config_path: PathBuf,
    credentials_path: PathBuf,
    runtime_state: Arc<RuntimeState>,
    runtime_logs: Arc<RuntimeLogStore>,
    chat_broadcast: Arc<ChatBroadcastHub>,
    gate: Arc<ApprovalGate>,
    input_gate: Arc<InputRequestGate>,
    secret_vault: SharedSecretVault,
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
    ) -> Result<Self> {
        let chat_broadcast = Arc::new(ChatBroadcastHub::new());
        let runtime_logs = Arc::new(RuntimeLogStore::new(
            pool.clone(),
            Some(chat_broadcast.clone()),
        ));
        let gate = ApprovalGate::new();
        let input_gate = InputRequestGate::new();
        let secret_vault = crate::secret_vault::SecretVault::new();
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        let commands = Arc::new(crate::commands::CommandService::new(
            crate::commands::RuntimeFacts {
                started_at: chrono::Utc::now().to_rfc3339(),
                listen: format!("{}:{}", config.host, config.port),
                hmac_auth: config.security.hmac_auth_enabled,
                kill_switch: orchestration.safety.kill_switch.clone(),
                protected_dirs: vec![
                    config.data_dir.clone(),
                    rushdino_common::init::canonical_home_dir(),
                ],
                workspaces_dir: config.data_dir.join("command-workspaces"),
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
            },
            pool.clone(),
            crate::commands::ArtifactStore::new(
                pool.clone(),
                &config,
                crate::provider_runtime::collect_trace_secrets(&credentials),
            ),
            crate::commands::process::ProcessService::new(
                crate::commands::process::Backend::detect(
                    &config.commands.process,
                    &config.data_dir,
                ),
                crate::commands::process::ExecutionStore::new(pool.clone()),
            ),
            crate::commands::approvals::Approvals::new(
                pool.clone(),
                gate.clone(),
                std::time::Duration::from_secs(config.commands.approval_ttl_secs),
            ),
        )?);
        let system_broker = Arc::new(
            LocalSystemBroker::new(
                gate.clone(),
                input_gate.clone(),
                runtime.clone(),
                secret_vault.clone(),
                orchestration.safety.clone(),
            )
            .with_plan(orchestration.clone())
            .with_commands(commands.clone())
            .with_codex_images(config_path.clone(), credentials_path.clone())
            .with_coding_agents(crate::coding_agents::CodingAgentProbe::from_config(
                &config.coding_agents,
            )),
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

        let guardrail_registry = state::GuardrailRegistry::new();
        let pending_oauth = state::PendingOAuthStore::new();
        let mcp_manager = McpManager::new();
        Ok(Self {
            orchestration,
            commands,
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
            guardrail_registry,
            pending_oauth,
            mcp_manager,
        })
    }

    /// Starts legacy workers once for this application. Keep the launch order:
    /// recovery, cron, engine, MCP/session setup.
    /// Recovery remains asynchronous; this does not add a recovery barrier.
    pub(crate) async fn start(self) -> Result<AppState> {
        let Self {
            orchestration,
            commands,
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
            guardrail_registry,
            pending_oauth,
            mcp_manager,
        } = self;
        // Fail closed before any worker can start.
        let hmac_auth = resolve_hmac_auth(&config, &credentials)?;
        if let Err(error) = rushdino_agent::sweep_trials(
            &rushdino_agent::experiments::TrialStore::new(runtime_state.pool()),
            &rushdino_agent::experiments::trials_dir(&config.data_dir),
            config.experiments.artifact_retention_days,
        )
        .await
        {
            tracing::warn!(%error, "trial sweep failed");
        }
        if let Err(error) = rushdino_agent::experiments::seed_skill_suites(
            &rushdino_agent::experiments::SuiteStore::new(runtime_state.pool()),
        )
        .await
        {
            tracing::warn!(%error, "skill suites not seeded");
        }
        if let Err(error) = rushdino_agent::project_team::ProjectTeam::new(
            runtime_state.pool(),
            Arc::new(rushdino_agent::AgentManager::new(
                config.data_dir.join("agents"),
            )),
        )
        .restore_pms()
        .await
        {
            tracing::warn!(%error, "Project PMs not restored");
        }
        // Reconcile stale runs in the background so it doesn't block server startup.
        let runtime_bg = runtime_state.agent_runtime();
        let booted_at = chrono::Utc::now().to_rfc3339();
        tokio::spawn(async move {
            if let Err(e) = runtime_bg.reconcile_incomplete_runs(&booted_at).await {
                tracing::warn!("background run reconciliation failed: {e}");
            }
        });
        spawn_cron_runtime(runtime_state.clone());
        crate::trace_retention::spawn_trace_retention(runtime_state.clone());
        crate::epoch_retention::spawn_epoch_retention(runtime_state.clone());
        commands.start_artifact_retention().await;
        commands.recover_executions().await;
        commands.recover_integrations().await;
        commands.recover_verifications().await;
        commands.start_event_feed();

        // Always enable rate limiting
        let rate_limiters = Some(Arc::new(EndpointLimiters::new()));

        // MCP: McpManager::new() is now instant (reqwest::Client is lazy).
        // The HTTP client is created on first reconcile, which happens after
        // the user configures MCP servers — not unconditionally at startup.
        let servers_bg = config.mcp_servers.clone();

        // Build the engine synchronously so the router is ready to serve accurate status
        // immediately (e.g. /healthz). Optional services (KG, MCP) are skipped on startup;
        // they are activated when the user enables them via config update.
        if let Err(err) = refresh_runtime_from_disk(runtime_state.as_ref(), None).await {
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

        orchestration
            .start_graph_dispatch(Arc::downgrade(&runtime_state), chat_broadcast.sender())
            .await?;
        let state = AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            config_path,
            credentials_path,
            gate,
            input_gate,
            hmac_auth,
            orchestration,
            commands,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            chat_broadcast,
            guardrail_registry,
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
            secret_vault,
        });
        crate::telegram::spawn(
            state.pool(),
            state.runtime.clone(),
            state.gate.clone(),
            state.input_gate.clone(),
            state.config_path.clone(),
            state.credentials_path.clone(),
        );
        crate::suite_schedules::spawn_suite_scheduler(state.clone());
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
