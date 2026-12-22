use std::{
    path::Path,
    sync::{Arc, RwLock},
};

use arc_swap::ArcSwap;
#[cfg(feature = "test-support")]
use arc_swap::ArcSwapOption;
use ipnet::IpNet;
use sqlx::SqlitePool;

use rushdino_agent::{AgentEngine, AgentRuntime, SharedSystemBroker};
use rushdino_common::{config::Provider, AppConfig, AppError, CredentialsConfig, Result};
use rushdino_providers::types::ThinkingLevel;
use rushdino_security::SecretRedactor;

use crate::{config_store::ConfigStore, gateway_catalog::GatewayCatalogs};

#[derive(Debug, Clone, Default)]
pub struct RuntimeStatus {
    pub chat_ready: bool,
    pub effective_profile_id: Option<String>,
    pub effective_provider_kind: Option<Provider>,
    pub unavailable_error: Option<String>,
}

pub struct RuntimeConfigPaths {
    pub config: std::path::PathBuf,
    pub credentials: std::path::PathBuf,
}

/// Immutable atomic snapshot of live server configuration, compiled proxy CIDRs, provider status, and engine.
#[derive(Clone)]
pub struct RuntimeSnapshot {
    pub config: Arc<AppConfig>,
    pub engine: Option<Arc<AgentEngine>>,
    pub status: RuntimeStatus,
    pub trusted_proxies: Arc<[IpNet]>,
}

fn parse_trusted_proxies(config: &AppConfig) -> Arc<[IpNet]> {
    config
        .security
        .trusted_proxies
        .iter()
        .filter_map(|s| s.parse::<IpNet>().ok())
        .collect::<Vec<_>>()
        .into()
}

pub struct RuntimeState {
    pub(crate) refresh_lock: tokio::sync::Mutex<()>,
    /// Activation survives unavailable providers and engine swaps. Changed under refresh_lock.
    pub(crate) engine_background_enabled: std::sync::atomic::AtomicBool,
    #[cfg(feature = "test-support")]
    pub(crate) test_codex_scratch_in: crate::codex_images::ScratchInOverride,
    safety: Arc<rushdino_agent::safety::Safety>,
    snapshot: Arc<ArcSwap<RuntimeSnapshot>>,
    config_store: Arc<ConfigStore>,
    redactor: Arc<SecretRedactor>,
    redactor_secrets: Arc<std::sync::Mutex<Option<Vec<String>>>>,
    catalogs: Arc<GatewayCatalogs>,
    cli_providers: Arc<crate::cli_providers::CliProvidersCache>,
    local_cli_cache: Arc<crate::local_cli::LocalCliCache>,
    token_sources: Arc<crate::provider_runtime::TokenSourceCache>,
    channel_outbox_notify: Arc<tokio::sync::Notify>,
    has_channels: Arc<std::sync::atomic::AtomicBool>,
    metrics_epoch: Arc<std::sync::atomic::AtomicU64>,
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    live_stream_bus: Arc<rushdino_agent::engine::live_stream::LiveStreamBus>,
    system_broker: SharedSystemBroker,
    /// Background processes agents started; they outlive engine swaps (ADR 0060).
    background_processes: Arc<rushdino_agent::background_processes::BackgroundProcesses>,
    /// Bots' browser tabs; they outlive engine swaps.
    browser: Arc<crate::browser::BrowserService>,
    /// Runtime-only override for the agent's thinking level.
    /// Shared with the engine via Arc so it survives engine swaps.
    pub thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    /// The outside-chat platforms, set once the app state builds them.
    channel_platforms: crate::channels::ChannelPlatformSlot,
    /// Bidirectional WSS/RPC gateway for connected Local Clients.
    client_gateway: Arc<crate::client_gateway::AxumClientGateway>,
    /// Media object storage (`local` or `s3`).
    blob_store: crate::blob_store::SharedBlobStore,
}

impl RuntimeState {
    pub(crate) fn set_channel_platforms(
        &self,
        platforms: Arc<crate::channels::ChannelPlatformRegistry>,
    ) {
        if self.channel_platforms.set(platforms).is_err() {
            tracing::warn!("channel platforms were already set; keeping the first registry");
        }
    }

    pub(crate) fn channel_platforms_slot(&self) -> crate::channels::ChannelPlatformSlot {
        self.channel_platforms.clone()
    }

    pub(crate) fn client_gateway(&self) -> &Arc<crate::client_gateway::AxumClientGateway> {
        &self.client_gateway
    }

    pub(crate) fn with_blob_store(
        mut self,
        blob_store: crate::blob_store::SharedBlobStore,
    ) -> Self {
        self.blob_store = blob_store;
        self
    }

    pub(crate) fn blob_store(&self) -> &crate::blob_store::SharedBlobStore {
        &self.blob_store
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
        let background_processes =
            rushdino_agent::background_processes::BackgroundProcesses::with_pool(
                initial_config.data_dir.join("background-processes"),
                pool.as_ref().clone(),
            );
        let browser = Arc::new(crate::browser::BrowserService::new(
            initial_config.data_dir.clone(),
            initial_config.browser.clone(),
        ));
        let initial_thinking = initial_config
            .agent
            .thinking_level
            .as_deref()
            .and_then(ThinkingLevel::parse);
        let trusted_proxies = parse_trusted_proxies(&initial_config);
        let default_blob_store = Arc::new(crate::blob_store::LocalBlobStore::new(
            initial_config.data_dir.join("blobs"),
        ));
        let catalogs = Arc::new(GatewayCatalogs::new(&initial_config));
        let snapshot = Arc::new(ArcSwap::from_pointee(RuntimeSnapshot {
            config: initial_config,
            engine: None,
            status: RuntimeStatus::default(),
            trusted_proxies,
        }));
        Self {
            background_processes,
            browser,
            refresh_lock: tokio::sync::Mutex::new(()),
            engine_background_enabled: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "test-support")]
            test_codex_scratch_in: Arc::new(ArcSwapOption::new(None)),
            safety,
            snapshot,
            config_store: Arc::new(ConfigStore::new(paths.config, paths.credentials)),
            redactor: Arc::new(SecretRedactor::new(Vec::new())),
            redactor_secrets: Arc::new(std::sync::Mutex::new(None)),
            catalogs,
            cli_providers: Arc::new(crate::cli_providers::CliProvidersCache::default()),
            local_cli_cache: Arc::new(crate::local_cli::LocalCliCache::default()),
            token_sources: Arc::new(crate::provider_runtime::TokenSourceCache::default()),
            channel_outbox_notify: Arc::new(tokio::sync::Notify::new()),
            has_channels: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            metrics_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            pool,
            runtime,
            live_stream_bus: Arc::new(rushdino_agent::engine::live_stream::LiveStreamBus::new()),
            system_broker,
            channel_platforms: crate::channels::ChannelPlatformSlot::default(),
            client_gateway: Arc::new(crate::client_gateway::AxumClientGateway::new()),
            blob_store: default_blob_store,
            thinking_level_override: Arc::new(RwLock::new(initial_thinking)),
        }
    }

    pub fn snapshot(&self) -> Arc<RuntimeSnapshot> {
        self.snapshot.load_full()
    }

    pub fn config(&self) -> Arc<AppConfig> {
        self.snapshot.load_full().config.clone()
    }

    /// The engine, or the provider error that keeps it unavailable from the same atomic snapshot.
    pub fn engine(&self) -> Result<Arc<AgentEngine>> {
        let snap = self.snapshot();
        snap.engine.clone().ok_or_else(|| {
            let unavailable = snap
                .status
                .unavailable_error
                .clone()
                .unwrap_or_else(|| "Connect a provider to start".to_owned());
            AppError::Provider(match unavailable.strip_prefix("provider error: ") {
                Some(message) => message.to_owned(),
                None => unavailable,
            })
        })
    }

    pub fn engine_opt(&self) -> Option<Arc<AgentEngine>> {
        self.snapshot.load_full().engine.clone()
    }

    pub fn trusted_proxies(&self) -> Arc<[IpNet]> {
        self.snapshot.load_full().trusted_proxies.clone()
    }

    pub(crate) fn background_choices(&self) -> crate::background_choice::BackgroundChoices {
        crate::background_choice::BackgroundChoices {
            snapshot: self.snapshot.clone(),
            config_store: self.config_store.clone(),
            catalogs: self.catalogs.clone(),
            cli_providers: self.cli_providers.clone(),
            token_sources: self.token_sources.clone(),
            redactor: self.redactor.clone(),
            redactor_secrets: self.redactor_secrets.clone(),
        }
    }

    pub(crate) fn catalogs(&self) -> &Arc<GatewayCatalogs> {
        &self.catalogs
    }

    pub(crate) fn cli_providers(&self) -> &crate::cli_providers::CliProvidersCache {
        &self.cli_providers
    }

    pub(crate) fn local_cli_cache(&self) -> &crate::local_cli::LocalCliCache {
        &self.local_cli_cache
    }

    pub(crate) fn token_sources(&self) -> &crate::provider_runtime::TokenSourceCache {
        &self.token_sources
    }

    pub(crate) fn channel_outbox_notify(&self) -> &Arc<tokio::sync::Notify> {
        &self.channel_outbox_notify
    }

    pub(crate) fn notify_channel_outbox(&self) {
        self.channel_outbox_notify.notify_one();
    }

    pub(crate) fn has_channels(&self) -> bool {
        self.has_channels.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn set_has_channels(&self, present: bool) {
        self.has_channels
            .store(present, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn metrics_epoch(&self) -> u64 {
        self.metrics_epoch
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn bump_metrics_epoch(&self) {
        self.metrics_epoch
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    pub fn status(&self) -> RuntimeStatus {
        self.snapshot.load_full().status.clone()
    }

    pub(crate) fn pool(&self) -> Arc<SqlitePool> {
        self.pool.clone()
    }

    pub(crate) fn agent_runtime(&self) -> Arc<AgentRuntime> {
        self.runtime.clone()
    }

    pub fn conversation_commit_notifier(&self) -> Arc<rushdino_agent::ConversationCommitNotifier> {
        self.runtime.commit_notifier()
    }

    pub fn live_stream_bus(&self) -> Arc<rushdino_agent::engine::live_stream::LiveStreamBus> {
        self.live_stream_bus.clone()
    }

    pub fn background_processes(
        &self,
    ) -> &Arc<rushdino_agent::background_processes::BackgroundProcesses> {
        &self.background_processes
    }

    pub(crate) fn browser(&self) -> &Arc<crate::browser::BrowserService> {
        &self.browser
    }

    pub(crate) fn system_broker(&self) -> SharedSystemBroker {
        self.system_broker.clone()
    }

    pub(crate) fn config_store(&self) -> &Arc<ConfigStore> {
        &self.config_store
    }

    pub(crate) fn config_path(&self) -> &Path {
        self.config_store.config_path()
    }

    pub(crate) fn credentials_path(&self) -> &Path {
        self.config_store.credentials_path()
    }

    pub(crate) fn redactor(&self) -> &Arc<SecretRedactor> {
        &self.redactor
    }

    pub(crate) fn update_redactor(&self, credentials: &CredentialsConfig) {
        let mut secrets = credentials.clone().with_env_fallbacks().secret_values();
        secrets.extend(crate::blob_store::storage_env_secrets());
        update_redactor_secrets_if_changed(&self.redactor, &self.redactor_secrets, secrets);
    }

    pub(crate) fn update_redactor_from_env_credentials(&self, credentials: &CredentialsConfig) {
        let mut secrets = credentials.secret_values();
        secrets.extend(crate::blob_store::storage_env_secrets());
        update_redactor_secrets_if_changed(&self.redactor, &self.redactor_secrets, secrets);
    }

    pub(crate) fn sync_thinking_level(&self, config: &AppConfig) {
        let parsed = config
            .agent
            .thinking_level
            .as_deref()
            .and_then(ThinkingLevel::parse);
        *self
            .thinking_level_override
            .write()
            .unwrap_or_else(|e| e.into_inner()) = parsed;
    }

    fn apply_runtime(
        &self,
        config: Arc<AppConfig>,
        engine: Option<Arc<AgentEngine>>,
        status: RuntimeStatus,
    ) {
        let trusted_proxies = parse_trusted_proxies(&config);
        self.snapshot.store(Arc::new(RuntimeSnapshot {
            config,
            engine,
            status,
            trusted_proxies,
        }));
    }

    pub(crate) fn update_available(
        &self,
        config: Arc<AppConfig>,
        engine: Arc<AgentEngine>,
        status: RuntimeStatus,
    ) {
        self.apply_runtime(config, Some(engine), status);
    }

    /// Publishes a saved config whose changes need no engine rebuild, atomically swapping `config`
    /// and `trusted_proxies` while keeping the current `engine` and `status`.
    pub(crate) fn update_config(&self, config: Arc<AppConfig>) {
        let trusted_proxies = parse_trusted_proxies(&config);
        self.snapshot.rcu(|current| RuntimeSnapshot {
            config: config.clone(),
            engine: current.engine.clone(),
            status: current.status.clone(),
            trusted_proxies: trusted_proxies.clone(),
        });
    }

    pub(crate) fn update_unavailable(&self, config: Arc<AppConfig>, status: RuntimeStatus) {
        self.apply_runtime(config, None, status);
    }
}

#[cfg(test)]
pub(crate) fn update_redactor_secrets(redactor: &SecretRedactor, credentials: &CredentialsConfig) {
    redactor.update_secrets(credentials.clone().with_env_fallbacks().secret_values());
}

pub(crate) fn update_redactor_secrets_if_changed(
    redactor: &SecretRedactor,
    last_secrets: &std::sync::Mutex<Option<Vec<String>>>,
    secrets: Vec<String>,
) {
    let mut guard = last_secrets.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref() == Some(&secrets) {
        return;
    }
    redactor.update_secrets(secrets.clone());
    *guard = Some(secrets);
}
