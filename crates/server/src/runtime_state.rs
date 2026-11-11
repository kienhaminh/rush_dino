use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use arc_swap::{ArcSwap, ArcSwapOption};
use sqlx::SqlitePool;

use rushdino_agent::{AgentEngine, AgentRuntime, SharedSystemBroker};
use rushdino_common::{config::Provider, AppConfig, AppError, Result};
use rushdino_knowledge_graph::KnowledgeGraphService;
use rushdino_providers::types::ThinkingLevel;
#[derive(Debug, Clone, Default)]
pub struct RuntimeStatus {
    pub chat_ready: bool,
    pub effective_profile_id: Option<String>,
    pub effective_provider_kind: Option<Provider>,
    pub unavailable_error: Option<String>,
}

pub struct RuntimeConfigPaths {
    pub config: PathBuf,
    pub credentials: PathBuf,
}

pub struct RuntimeState {
    pub(crate) refresh_lock: tokio::sync::Mutex<()>,
    pub(crate) config_write_lock: tokio::sync::Mutex<()>,
    #[cfg(feature = "test-support")]
    pub(crate) test_jev: ArcSwapOption<rushdino_common::jev::JevClient>,
    // Held by every background owner, so dispatch ownership outlives the HTTP router.
    orchestration: Arc<crate::orchestration::OrchestrationService>,
    engine: Arc<ArcSwapOption<AgentEngine>>,
    config: Arc<ArcSwap<AppConfig>>,
    knowledge_graph: Arc<ArcSwapOption<KnowledgeGraphService>>,
    status: Arc<ArcSwap<RuntimeStatus>>,
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    system_broker: SharedSystemBroker,
    /// Background processes agents started; they outlive engine swaps (ADR 0060).
    background_processes: Arc<rushdino_agent::background_processes::BackgroundProcesses>,
    config_path: PathBuf,
    credentials_path: PathBuf,
    /// Runtime-only override for the agent's thinking level.
    /// Shared with the engine via Arc so it survives engine swaps.
    pub thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    /// Broadcast channel sender for pushing runtime events to WebSocket clients.
    pub broadcast_tx: tokio::sync::broadcast::Sender<serde_json::Value>,
}

impl RuntimeState {
    pub(crate) fn orchestration(&self) -> &Arc<crate::orchestration::OrchestrationService> {
        &self.orchestration
    }

    pub fn new(
        initial_config: Arc<AppConfig>,
        pool: Arc<SqlitePool>,
        runtime: Arc<AgentRuntime>,
        system_broker: SharedSystemBroker,
        paths: RuntimeConfigPaths,
        broadcast_tx: tokio::sync::broadcast::Sender<serde_json::Value>,
        orchestration: Arc<crate::orchestration::OrchestrationService>,
    ) -> Self {
        runtime.set_permission_policy(initial_config.security.permission_policy);
        let config = Arc::new(ArcSwap::new(initial_config.clone()));
        orchestration.set_background(Arc::new(crate::background_choice::BackgroundChoices {
            config: config.clone(),
            credentials_path: paths.credentials.clone(),
            pool: pool.clone(),
        }));
        let background_processes = rushdino_agent::background_processes::BackgroundProcesses::new(
            initial_config.data_dir.join("background-processes"),
        );
        background_processes
            .watch_kill_switch(orchestration.safety.kill_switch.subscribe_engagements());
        runtime
            .caller_tokens()
            .watch_kill_switch(orchestration.safety.kill_switch.subscribe_engagements());
        Self {
            background_processes,
            refresh_lock: tokio::sync::Mutex::new(()),
            config_write_lock: tokio::sync::Mutex::new(()),
            #[cfg(feature = "test-support")]
            test_jev: ArcSwapOption::new(None),
            orchestration,
            engine: Arc::new(ArcSwapOption::new(None)),
            config,
            knowledge_graph: Arc::new(ArcSwapOption::new(None)),
            status: Arc::new(ArcSwap::new(Arc::new(RuntimeStatus::default()))),
            pool,
            runtime,
            system_broker,
            config_path: paths.config,
            credentials_path: paths.credentials,
            thinking_level_override: Arc::new(RwLock::new(
                initial_config
                    .agent
                    .thinking_level
                    .as_deref()
                    .and_then(ThinkingLevel::parse),
            )),
            broadcast_tx,
        }
    }

    pub fn config(&self) -> Arc<AppConfig> {
        self.config.load_full()
    }

    /// The engine, or the provider error that keeps it unavailable. `unavailable_error` is
    /// already displayed with the provider prefix, which the returned error adds again.
    pub fn engine(&self) -> Result<Arc<AgentEngine>> {
        self.engine.load_full().ok_or_else(|| {
            let unavailable = self
                .status()
                .unavailable_error
                .unwrap_or_else(|| "Connect a provider to start".to_owned());
            AppError::Provider(match unavailable.strip_prefix("provider error: ") {
                Some(message) => message.to_owned(),
                None => unavailable,
            })
        })
    }

    pub fn engine_opt(&self) -> Option<Arc<AgentEngine>> {
        self.engine.load_full()
    }

    pub(crate) fn background_choices(&self) -> crate::background_choice::BackgroundChoices {
        crate::background_choice::BackgroundChoices {
            config: self.config.clone(),
            credentials_path: self.credentials_path.clone(),
            pool: self.pool.clone(),
        }
    }

    pub fn knowledge_graph(&self) -> Option<Arc<KnowledgeGraphService>> {
        self.knowledge_graph.load_full()
    }

    pub fn status(&self) -> RuntimeStatus {
        (*self.status.load_full()).clone()
    }

    pub(crate) fn pool(&self) -> Arc<SqlitePool> {
        self.pool.clone()
    }

    pub(crate) fn agent_runtime(&self) -> Arc<AgentRuntime> {
        self.runtime.clone()
    }

    pub fn background_processes(
        &self,
    ) -> &Arc<rushdino_agent::background_processes::BackgroundProcesses> {
        &self.background_processes
    }

    /// The caller tokens agents' shells and background processes hold (ADR 0061).
    pub fn caller_tokens(&self) -> &Arc<rushdino_agent::caller_tokens::CallerTokens> {
        self.runtime.caller_tokens()
    }

    pub(crate) fn system_broker(&self) -> SharedSystemBroker {
        self.system_broker.clone()
    }

    pub(crate) fn broadcast_tx(&self) -> tokio::sync::broadcast::Sender<serde_json::Value> {
        self.broadcast_tx.clone()
    }

    pub(crate) fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub(crate) fn credentials_path(&self) -> &Path {
        &self.credentials_path
    }

    pub(crate) fn update_available(
        &self,
        config: Arc<AppConfig>,
        engine: Arc<AgentEngine>,
        knowledge_graph: Option<Arc<KnowledgeGraphService>>,
        status: RuntimeStatus,
    ) {
        self.runtime
            .set_permission_policy(config.security.permission_policy);
        self.config.store(config);
        self.engine.store(Some(engine));
        self.knowledge_graph.store(knowledge_graph);
        self.status.store(Arc::new(status));
    }

    /// Publishes a saved config whose changes need no engine rebuild, such as Main chat's
    /// picked model, so the next run that names no model sees it.
    pub(crate) fn update_config(&self, config: Arc<AppConfig>) {
        self.config.store(config);
    }

    pub(crate) fn set_permission_policy(&self, policy: rushdino_common::config::PermissionPolicy) {
        self.runtime.set_permission_policy(policy);
    }

    pub(crate) async fn lock_config_file(&self) -> Result<rushdino_common::config::ConfigLock> {
        let path = self.config_path.clone();
        tokio::task::spawn_blocking(move || rushdino_common::config::lock_config(&path))
            .await
            .map_err(|error| AppError::Agent(format!("configuration lock failed: {error}")))?
    }

    pub(crate) fn update_unavailable(&self, config: Arc<AppConfig>, status: RuntimeStatus) {
        self.runtime
            .set_permission_policy(config.security.permission_policy);
        self.config.store(config);
        self.engine.store(None);
        self.knowledge_graph.store(None);
        self.status.store(Arc::new(status));
    }
}
