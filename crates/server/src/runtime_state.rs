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
    pub background_ready: bool,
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
    // Held by every background owner, so dispatch ownership outlives the HTTP router.
    orchestration: Arc<crate::orchestration::OrchestrationService>,
    engine: Arc<ArcSwapOption<AgentEngine>>,
    background_engine: ArcSwapOption<AgentEngine>,
    config: Arc<ArcSwap<AppConfig>>,
    knowledge_graph: Arc<ArcSwapOption<KnowledgeGraphService>>,
    status: Arc<ArcSwap<RuntimeStatus>>,
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    system_broker: SharedSystemBroker,
    config_path: PathBuf,
    credentials_path: PathBuf,
    /// Runtime-only override for the agent's thinking level.
    /// Shared with the engine via Arc so it survives engine swaps.
    pub thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    /// Broadcast channel sender for pushing runtime events to WebSocket clients.
    pub broadcast_tx: tokio::sync::broadcast::Sender<serde_json::Value>,
}

impl RuntimeState {
    pub(crate) fn spend(&self) -> Arc<rushdino_agent::spend::SpendLedger> {
        self.orchestration.spend.clone()
    }

    pub(crate) fn safety(&self) -> Arc<rushdino_agent::safety::Safety> {
        self.orchestration.safety.clone()
    }

    pub(crate) fn set_graph_profile(&self, profile: Option<(String, String)>) {
        self.orchestration.set_graph_profile(profile);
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
        Self {
            refresh_lock: tokio::sync::Mutex::new(()),
            orchestration,
            engine: Arc::new(ArcSwapOption::new(None)),
            background_engine: ArcSwapOption::empty(),
            config: Arc::new(ArcSwap::new(initial_config.clone())),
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

    pub fn engine(&self) -> Result<Arc<AgentEngine>> {
        self.engine.load_full().ok_or_else(|| {
            let status = self.status();
            AppError::Provider(
                status
                    .unavailable_error
                    .unwrap_or_else(|| "Connect a provider to start".to_owned()),
            )
        })
    }

    pub fn engine_opt(&self) -> Option<Arc<AgentEngine>> {
        self.engine.load_full()
    }

    pub fn background_engine(&self) -> Result<Arc<AgentEngine>> {
        self.background_engine.load_full().ok_or_else(|| {
            AppError::Provider("Choose a background model in Settings → Providers".to_owned())
        })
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
        self.config.store(config);
        self.background_engine
            .store(status.background_ready.then(|| engine.clone()));
        self.engine.store(Some(engine));
        self.knowledge_graph.store(knowledge_graph);
        self.status.store(Arc::new(status));
    }

    pub(crate) fn update_unavailable(&self, config: Arc<AppConfig>, status: RuntimeStatus) {
        self.config.store(config);
        self.background_engine.store(None);
        self.engine.store(None);
        self.knowledge_graph.store(None);
        self.status.store(Arc::new(status));
    }
}
