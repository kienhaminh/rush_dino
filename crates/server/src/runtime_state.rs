use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use arc_swap::{ArcSwap, ArcSwapOption};
use sqlx::SqlitePool;

use rushdino_agent::{AgentEngine, AgentRuntime, SharedSystemBroker};
use rushdino_common::{config::Provider, AppConfig, AppError, Result};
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
    /// Activation survives unavailable providers and engine swaps. Changed under refresh_lock.
    pub(crate) engine_background_enabled: std::sync::atomic::AtomicBool,
    pub(crate) config_write_lock: tokio::sync::Mutex<()>,
    #[cfg(feature = "test-support")]
    pub(crate) test_jev: ArcSwapOption<rushdino_common::jev::JevClient>,
    safety: Arc<rushdino_agent::safety::Safety>,
    engine: Arc<ArcSwapOption<AgentEngine>>,
    config: Arc<ArcSwap<AppConfig>>,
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
    /// The Spaces the binary lists; set once at startup, before the first engine is built.
    spaces: std::sync::OnceLock<Arc<crate::spaces::SpaceHost>>,
}

impl RuntimeState {
    pub(crate) fn set_spaces(&self, spaces: Arc<crate::spaces::SpaceHost>) {
        if self.spaces.set(spaces).is_err() {
            tracing::warn!("spaces were already set; keeping the first list");
        }
    }

    pub(crate) fn spaces(&self) -> Option<&Arc<crate::spaces::SpaceHost>> {
        self.spaces.get()
    }

    /// Makes `spaces` the live `[spaces]` setting and switches the listed Spaces to match it.
    pub(crate) async fn switch_spaces(&self, spaces: &rushdino_common::config::SpacesConfig) {
        let mut live = (*self.config()).clone();
        live.spaces = spaces.clone();
        self.update_config(Arc::new(live));
        if let Some(host) = self.spaces() {
            let engine = self.engine_opt();
            host.switch_engine(&spaces.enabled, engine.as_deref()).await;
        }
    }

    pub fn safety(&self) -> &Arc<rushdino_agent::safety::Safety> {
        &self.safety
    }

    pub fn new(
        initial_config: Arc<AppConfig>,
        pool: Arc<SqlitePool>,
        runtime: Arc<AgentRuntime>,
        system_broker: SharedSystemBroker,
        paths: RuntimeConfigPaths,
        safety: Arc<rushdino_agent::safety::Safety>,
    ) -> Self {
        runtime.set_permission_policy(initial_config.security.permission_policy);
        runtime.set_sandbox(initial_config.security.sandbox);
        let config = Arc::new(ArcSwap::new(initial_config.clone()));
        let background_processes = rushdino_agent::background_processes::BackgroundProcesses::new(
            initial_config.data_dir.join("background-processes"),
        );
        Self {
            background_processes,
            refresh_lock: tokio::sync::Mutex::new(()),
            engine_background_enabled: std::sync::atomic::AtomicBool::new(false),
            config_write_lock: tokio::sync::Mutex::new(()),
            #[cfg(feature = "test-support")]
            test_jev: ArcSwapOption::new(None),
            safety,
            engine: Arc::new(ArcSwapOption::new(None)),
            config,
            status: Arc::new(ArcSwap::new(Arc::new(RuntimeStatus::default()))),
            pool,
            runtime,
            system_broker,
            config_path: paths.config,
            credentials_path: paths.credentials,
            spaces: std::sync::OnceLock::new(),
            thinking_level_override: Arc::new(RwLock::new(
                initial_config
                    .agent
                    .thinking_level
                    .as_deref()
                    .and_then(ThinkingLevel::parse),
            )),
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
        }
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
        status: RuntimeStatus,
    ) {
        self.runtime
            .set_permission_policy(config.security.permission_policy);
        self.runtime.set_sandbox(config.security.sandbox);
        self.config.store(config);
        self.engine.store(Some(engine));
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

    pub(crate) fn set_sandbox(&self, on: bool) {
        self.runtime.set_sandbox(on);
    }

    /// The operator's Sandbox switch as the next shell launch reads it.
    pub(crate) fn sandbox(&self) -> bool {
        self.runtime.sandbox()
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
        self.runtime.set_sandbox(config.security.sandbox);
        self.config.store(config);
        self.engine.store(None);
        self.status.store(Arc::new(status));
    }
}
