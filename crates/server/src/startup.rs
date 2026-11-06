//! Provider-independent services and the one-shot legacy startup boundary.
//!
//! Construct resources before starting workers. Provider refresh only replaces
//! the engine held by RuntimeState; it does not recreate these shared services.
use std::{path::PathBuf, sync::Arc};

use crate::{
    chat_broadcast::ChatBroadcastHub,
    cron_runtime::spawn_cron_runtime,
    input_request_gate::InputRequestGate,
    log_runtime,
    mcp_manager::McpManager,
    provider_runtime::refresh_runtime_from_disk,
    runtime_log_store::RuntimeLogStore,
    runtime_state::RuntimeState,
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
    runtime_state: Arc<RuntimeState>,
    runtime_logs: Arc<RuntimeLogStore>,
    chat_broadcast: Arc<ChatBroadcastHub>,
    input_gate: Arc<InputRequestGate>,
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
        api_endpoint: (String, u16),
    ) -> Result<Self> {
        let chat_broadcast = Arc::new(ChatBroadcastHub::new());
        let runtime_logs = Arc::new(RuntimeLogStore::new(
            pool.clone(),
            Some(chat_broadcast.clone()),
        ));
        let input_gate = InputRequestGate::with_durable_store(pool.clone());
        let runtime = Arc::new(AgentRuntime::new(pool.clone()));
        let commands = Arc::new(crate::commands::CommandService::new(
            crate::commands::RuntimeFacts {
                started_at: chrono::Utc::now().to_rfc3339(),
                listen: format!("{}:{}", config.host, config.port),
                kill_switch: orchestration.safety.kill_switch.clone(),
                protected_dirs: vec![
                    config.data_dir.clone(),
                    rushdino_common::init::canonical_home_dir(),
                ],
                workspaces_dir: config.data_dir.join("command-workspaces"),
                data_dir: config.data_dir.clone(),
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
        )?);
        let system_broker = Arc::new(
            LocalSystemBroker::new(
                input_gate.clone(),
                runtime.clone(),
                orchestration.safety.clone(),
                api_endpoint.0,
                api_endpoint.1,
            )
            .with_workflow(orchestration.clone())
            .with_commands(commands.clone())
            .with_codex_images(config_path.clone(), credentials_path.clone())
            .with_user_messages(config_path.clone(), credentials_path.clone())
            .with_local_clis(crate::local_cli::LocalCliProbe::from_config(
                &config.local_clis,
            )),
        ) as rushdino_agent::SharedSystemBroker;
        orchestration.set_commands(commands.clone());
        let runtime_state = Arc::new(RuntimeState::new(
            config.clone(),
            pool.clone(),
            runtime.clone(),
            system_broker.clone(),
            crate::runtime_state::RuntimeConfigPaths {
                config: config_path.clone(),
                credentials: credentials_path,
            },
            chat_broadcast.sender(),
            orchestration.clone(),
        ));
        commands.set_workflow_agents(Arc::new(crate::orchestration::RuntimeWorkflowAgents::new(
            Arc::downgrade(&runtime_state),
        )));

        let pending_oauth = state::PendingOAuthStore::new();
        let mcp_manager = McpManager::new();
        Ok(Self {
            orchestration,
            commands,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            chat_broadcast,
            input_gate,
            pending_oauth,
            mcp_manager,
        })
    }

    /// Starts legacy workers once for this application. Keep the launch order:
    /// recovery, cron, engine, MCP/session setup.
    /// Reconcile interrupted runs before restoring approval workers or accepting traffic.
    pub(crate) async fn start(self) -> Result<AppState> {
        let Self {
            orchestration,
            commands,
            config,
            credentials,
            runtime_state,
            runtime_logs,
            chat_broadcast,
            input_gate,
            pending_oauth,
            mcp_manager,
        } = self;
        let hmac_auth = Arc::new(crate::request_auth::HmacAuthState::new(
            crate::request_auth::secret_bytes(credentials.api_secret().ok_or_else(|| {
                rushdino_common::AppError::Validation("no operator API secret".into())
            })?),
        ));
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
        let booted_at = chrono::Utc::now();
        rushdino_agent::dreaming::runs::mark_boot(booted_at);
        if let Err(error) =
            rushdino_agent::dreaming::runs::interrupt_stale(runtime_state.pool().as_ref()).await
        {
            tracing::warn!(%error, "interrupted dreams not marked");
        }
        if let Err(error) =
            rushdino_agent::main_questions::withdraw_stale(runtime_state.pool().as_ref()).await
        {
            tracing::warn!(%error, "questions left waiting for the user not withdrawn");
        }
        let runtime_bg = runtime_state.agent_runtime();
        let booted_at = booted_at.to_rfc3339();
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
        if let Err(error) =
            rushdino_agent::shell_inflight::surface_unknown(runtime_state.pool()).await
        {
            tracing::warn!(%error, "interrupted shells were not surfaced");
        }
        // Clear abandoned claims before the router or scheduler can start a run.
        let cron = rushdino_agent::cron_manager::CronManager::new(runtime_state.pool());
        if let Err(error) = cron.recover_claims().await {
            tracing::error!(%error, "failed to recover cron claims; scheduler stopped");
        } else {
            spawn_cron_runtime(runtime_state.clone());
        }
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
        rushdino_agent::durable_shell::DurableShellStore::restore_tokens(
            runtime_state.pool(),
            runtime_state.agent_runtime().caller_tokens(),
        )
        .await?;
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

        let environments = Arc::new(crate::environments::EnvironmentService::new(
            &config.data_dir,
            runtime_state.pool(),
            config.commands.process.clone(),
        ));
        orchestration.set_environments(environments.clone());
        commands.set_environments(environments.clone());
        orchestration
            .start_graph_dispatch(Arc::downgrade(&runtime_state), chat_broadcast.sender())
            .await?;
        let state = AppState::new(AppStateConfig {
            runtime: runtime_state.clone(),
            input_gate,
            hmac_auth,
            commands,
            rate_limiters,
            runtime_logs: runtime_logs.clone(),
            chat_broadcast,
            pending_oauth,
            mcp_manager: mcp_manager.clone(),
            environments,
        });
        state.environments.recover().await;
        crate::environments::spawn_collector(Arc::downgrade(&state.environments));
        crate::telegram::spawn(
            state.pool(),
            state.runtime.clone(),
            state.input_gate.clone(),
            state.config_path.clone(),
            state.credentials_path.clone(),
        );
        crate::suite_schedules::spawn_suite_scheduler(state.clone());
        crate::dream_schedule::spawn_dream_scheduler(state.clone());
        crate::openrouter_catalog::spawn_sync(&state.openrouter_catalog, state.config_path.clone());
        crate::opencode_catalog::spawn_sync(state.clone());
        crate::routes::metrics_subscriptions::spawn_refresh(
            state.clone(),
            crate::routes::metrics_subscriptions::REFRESH_EVERY,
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
