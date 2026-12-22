use std::{path::Path, sync::Arc, time::Instant};

use rushdino_security::{pairing::PairingStore, rate_limit::EndpointLimiters};
#[cfg(feature = "test-support")]
use tokio::sync::RwLock;

use crate::input_request_gate::InputRequestGate;
use crate::mcp_manager::McpManager;
use crate::pending_oauth::{PendingOAuthStore, PendingOpenRouterOAuthStore};
use crate::request_auth::HmacAuthState;
use crate::runtime_log_store::RuntimeLogStore;
use crate::runtime_state::{RuntimeState, RuntimeStatus};
use rushdino_agent::AgentEngine;
use rushdino_common::{AppConfig, Result};

#[derive(Clone)]
pub struct AppState {
    pub(crate) workers: Arc<crate::workers::WorkerSupervisor>,
    pub(crate) workers_started: Arc<tokio::sync::OnceCell<()>>,
    pub(crate) conversation_feed_epoch: uuid::Uuid,
    pub(crate) conversation_event_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) host_metrics: Arc<crate::host_metrics::HostMetricsCollector>,
    pub(crate) metrics_cache: Arc<crate::metrics_service::MetricsCache>,
    pub(crate) dictation_slots: Arc<tokio::sync::Semaphore>,
    pub runtime: Arc<RuntimeState>,
    pub start_time: Instant,
    /// Session-scoped input request gate for interactive question/form tools.
    pub input_gate: Arc<InputRequestGate>,
    /// The operator's HMAC secret; operator authentication is always on (ADR 0063).
    pub(crate) hmac_auth: Arc<HmacAuthState>,
    pub(crate) operator: Arc<crate::operator::OperatorIdentity>,
    /// Per-endpoint rate limiters — `None` when rate limiting is disabled.
    pub(crate) rate_limiters: Option<Arc<EndpointLimiters>>,
    /// SQLite-backed runtime logs store.
    pub runtime_logs: Arc<RuntimeLogStore>,
    /// Temporary OAuth PKCE sessions for UI-driven headless login.
    pub(crate) pending_oauth: Arc<PendingOAuthStore>,
    #[cfg(feature = "test-support")]
    pub pending_openrouter_oauth: Arc<PendingOpenRouterOAuthStore>,
    #[cfg(not(feature = "test-support"))]
    pub(crate) pending_openrouter_oauth: Arc<PendingOpenRouterOAuthStore>,
    pub(crate) oauth_callback: Arc<crate::oauth_callback::OAuthCallback>,
    #[cfg(feature = "test-support")]
    openrouter_oauth_endpoint: Arc<RwLock<String>>,
    /// MCP server manager — manages connections and discovered tools.
    pub(crate) mcp_manager: Arc<McpManager>,
    /// Per-bot Telegram Bot API connections and long-poll workers.
    pub(crate) telegram: Arc<crate::telegram::TelegramManager>,
    pub(crate) channel_platforms: Arc<crate::channels::ChannelPlatformRegistry>,
    /// In-memory challenge-bound pairing store for desktop clients.
    pub(crate) pairing: Arc<PairingStore>,
    /// Desktops that sign with their own key, and the connect codes that register them.
    pub(crate) devices: Arc<crate::devices::DeviceRegistry>,
    pub(crate) uploads: Arc<crate::uploads::UploadRegistry>,
    pub(crate) transfers: Arc<crate::state_transfer::TransferJobs>,
    /// Coding agent CLI installs and sign-ins a desktop started on this machine.
    pub(crate) cli_setup: Arc<crate::cli_setup::CliSetupRegistry>,
    /// The operator's GitHub account and the pull requests linked to tasks.
    pub(crate) github: Arc<crate::github::GithubService>,
    pub(crate) hosted_update: Option<Arc<crate::update_maintenance::HostedDeployment>>,
    /// Serialize release checks and hosted deployment requests.
    pub(crate) update_check_lock: Arc<tokio::sync::Mutex<()>>,
    /// The proxy bots' commands connect through; it records where they go.
    pub(crate) egress: Arc<crate::egress::EgressProxy>,
    /// The remote port: its mode, certificate pin and the addresses it has shut out.
    pub(crate) remote: Arc<crate::remote::Remote>,
    pub(crate) client_gateway: Arc<crate::client_gateway::AxumClientGateway>,
    pub(crate) eval_runs_cancel: Arc<
        tokio::sync::Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>,
    >,
}

/// The application composes the chat runtime with its owners.
pub(crate) struct AppStateConfig {
    pub runtime: Arc<RuntimeState>,
    pub operator: Arc<crate::operator::OperatorIdentity>,
    pub input_gate: Arc<InputRequestGate>,
    pub hmac_auth: Arc<HmacAuthState>,
    pub rate_limiters: Option<Arc<EndpointLimiters>>,
    pub runtime_logs: Arc<RuntimeLogStore>,
    pub pending_oauth: Arc<PendingOAuthStore>,
    pub mcp_manager: Arc<McpManager>,
    pub devices: Arc<crate::devices::DeviceRegistry>,
    pub egress: Arc<crate::egress::EgressProxy>,
    pub remote: Arc<crate::remote::Remote>,
    pub client_gateway: Arc<crate::client_gateway::AxumClientGateway>,
}

impl AppState {
    pub(crate) fn new(cfg: AppStateConfig) -> Self {
        let telegram = Arc::new(crate::telegram::TelegramManager::new(
            cfg.runtime.credentials_path().to_path_buf(),
            cfg.runtime.redactor().clone(),
        ));
        let mut platforms = crate::channels::ChannelPlatformRegistry::new();
        platforms.register(telegram.clone());
        let channel_platforms = Arc::new(platforms);
        cfg.runtime.set_channel_platforms(channel_platforms.clone());
        let github = Arc::new(crate::github::GithubService::new(Arc::clone(
            cfg.runtime.config_store(),
        )));
        cfg.mcp_manager.use_github_accounts(github.accounts());
        Self {
            workers: crate::workers::WorkerSupervisor::new(),
            workers_started: Arc::new(tokio::sync::OnceCell::new()),
            conversation_feed_epoch: uuid::Uuid::new_v4(),
            conversation_event_slots: Arc::new(tokio::sync::Semaphore::new(32)),
            host_metrics: Arc::new(crate::host_metrics::HostMetricsCollector::default()),
            metrics_cache: Arc::new(crate::metrics_service::MetricsCache::default()),
            operator: cfg.operator,
            runtime: cfg.runtime,
            start_time: Instant::now(),
            dictation_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            input_gate: cfg.input_gate,
            hmac_auth: cfg.hmac_auth,
            rate_limiters: cfg.rate_limiters,
            runtime_logs: cfg.runtime_logs,
            pending_oauth: cfg.pending_oauth,
            pending_openrouter_oauth: PendingOpenRouterOAuthStore::new(),
            oauth_callback: Arc::default(),
            #[cfg(feature = "test-support")]
            openrouter_oauth_endpoint: Arc::new(RwLock::new(
                rushdino_auth::OPENROUTER_TOKEN_URL.to_owned(),
            )),
            mcp_manager: cfg.mcp_manager,
            telegram,
            channel_platforms,
            pairing: Arc::new(PairingStore::default()),
            devices: cfg.devices,
            uploads: Arc::default(),
            transfers: Arc::default(),
            cli_setup: Arc::default(),
            github,
            hosted_update: crate::update_maintenance::HostedDeployment::configured().map(Arc::new),
            update_check_lock: Arc::new(tokio::sync::Mutex::new(())),
            egress: cfg.egress,
            remote: cfg.remote,
            client_gateway: cfg.client_gateway,
            eval_runs_cancel: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub(crate) fn blob_store(&self) -> &crate::blob_store::SharedBlobStore {
        self.runtime.blob_store()
    }

    /// Only the integration-test executable opts in; production startup keeps its quotas.
    #[cfg(feature = "test-support")]
    pub fn with_relaxed_limits_for_tests(mut self) -> Self {
        use rushdino_security::rate_limit::IpRateLimiter;
        self.rate_limiters = Some(Arc::new(EndpointLimiters {
            chat: IpRateLimiter::new(100, 200),
            conversations: IpRateLimiter::new(200, 200),
            pair_start: IpRateLimiter::per_minute(100, 100),
            pair_complete: IpRateLimiter::per_minute(200, 200),
            device_register: IpRateLimiter::per_minute(100, 100),
        }));
        self
    }

    #[cfg(feature = "test-support")]
    pub fn set_codex_image_scratch_in_for_tests(&self, parent: Option<std::path::PathBuf>) {
        self.runtime
            .test_codex_scratch_in
            .store(parent.map(Arc::new));
    }

    /// Points the sign-in callback at `port` instead of the provider's registered one.
    #[cfg(feature = "test-support")]
    pub fn set_oauth_callback_port_for_tests(&self, port: u16) {
        self.oauth_callback.set_port_for_tests(port);
    }

    /// Sends GitHub requests to `base` as the GitHub connector's sign-in only (never the
    /// machine's `gh` or `RUSHDINO_GITHUB_TOKEN`).
    #[cfg(feature = "test-support")]
    pub fn use_github_for_tests(&self, base: &str) {
        self.github.use_github_for_tests(base, None, false);
    }

    /// Runs one refresh of the pull requests linked to tasks.
    #[cfg(feature = "test-support")]
    pub async fn refresh_pull_requests_for_tests(&self) -> rushdino_common::Result<()> {
        self.github.refresh(&self.pool()).await
    }

    #[cfg(feature = "test-support")]
    pub async fn set_telegram_api_base_for_tests(&self, base: &str) {
        self.telegram.set_api_base_for_tests(base).await;
    }

    #[cfg(feature = "test-support")]
    pub fn hmac_secret_for_tests(&self) -> &[u8] {
        self.hmac_auth.secret()
    }

    #[cfg(feature = "test-support")]
    pub fn spawn_subscription_refresh_for_tests(
        &self,
        every: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        crate::provider_runtime::subscriptions::spawn_refresh(self.clone(), every)
    }

    #[cfg(feature = "test-support")]
    pub async fn set_openrouter_oauth_endpoint_for_tests(&self, endpoint: &str) {
        *self.openrouter_oauth_endpoint.write().await = endpoint.to_owned();
    }

    pub(crate) async fn openrouter_oauth_endpoint(&self) -> String {
        #[cfg(feature = "test-support")]
        {
            self.openrouter_oauth_endpoint.read().await.clone()
        }
        #[cfg(not(feature = "test-support"))]
        {
            rushdino_auth::OPENROUTER_TOKEN_URL.to_owned()
        }
    }

    pub fn config_store(&self) -> &Arc<crate::config_store::ConfigStore> {
        self.runtime.config_store()
    }

    pub(crate) fn catalogs(&self) -> &Arc<crate::gateway_catalog::GatewayCatalogs> {
        self.runtime.catalogs()
    }

    pub fn config_path(&self) -> &Path {
        self.runtime.config_path()
    }

    pub fn credentials_path(&self) -> &Path {
        self.runtime.credentials_path()
    }

    pub fn config(&self) -> Arc<AppConfig> {
        self.runtime.config()
    }

    pub fn engine(&self) -> Result<Arc<AgentEngine>> {
        self.runtime.engine()
    }

    pub fn engine_opt(&self) -> Option<Arc<AgentEngine>> {
        self.runtime.engine_opt()
    }

    pub fn runtime_status(&self) -> RuntimeStatus {
        self.runtime.status()
    }

    pub fn pool(&self) -> Arc<sqlx::SqlitePool> {
        self.runtime.pool()
    }

    pub(crate) fn space_store(&self) -> crate::spaces::SpaceStore {
        crate::spaces::SpaceStore::new(self.pool(), self.config().data_dir.clone())
    }
}
