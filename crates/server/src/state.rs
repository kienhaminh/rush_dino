use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_security::rate_limit::EndpointLimiters;
use tokio::sync::RwLock;

use crate::input_request_gate::InputRequestGate;
use crate::mcp_manager::McpManager;
use crate::request_auth::{BrowserSessions, HmacAuthState};
use crate::runtime_log_store::RuntimeLogStore;
use crate::runtime_state::{RuntimeState, RuntimeStatus};
use rushdino_agent::AgentEngine;
use rushdino_auth::oauth_pkce::PendingOAuthLogin;
use rushdino_common::{AppConfig, Result};

#[derive(Clone, Debug)]
pub struct PendingOAuthSession {
    pub profile_id: String,
    pub verifier: String,
    pub state: String,
    pub auth_url: String,
    pub created_at: Instant,
}

impl PendingOAuthSession {
    pub fn from_login(profile_id: String, login: PendingOAuthLogin, created_at: Instant) -> Self {
        Self {
            profile_id,
            verifier: login.verifier,
            state: login.state,
            auth_url: login.auth_url,
            created_at,
        }
    }
}

/// How a sign-in that the browser finished at the local callback ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuthOutcome {
    Connected,
    Failed(String),
}

#[derive(Default)]
pub struct PendingOAuthStore {
    sessions: RwLock<HashMap<String, PendingOAuthSession>>,
    outcomes: RwLock<HashMap<String, (OAuthOutcome, Instant)>>,
}

/// How long the web can still read how a callback sign-in ended.
const OUTCOME_TTL: Duration = Duration::from_secs(600);
const OPENROUTER_PENDING_LIMIT: usize = 128;
pub(crate) const OPENROUTER_OAUTH_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
pub struct PendingOpenRouterOAuthSession {
    pub profile_id: String,
    pub verifier: String,
    pub state: String,
    pub callback_url: String,
    pub created_at: Instant,
    pub(crate) completing: bool,
}

#[derive(Default)]
pub struct PendingOpenRouterOAuthStore {
    sessions: RwLock<HashMap<String, PendingOpenRouterOAuthSession>>,
}

impl PendingOpenRouterOAuthStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub async fn insert(&self, session_id: String, session: PendingOpenRouterOAuthSession) {
        let mut sessions = self.sessions.write().await;
        let now = Instant::now();
        sessions.retain(|_, pending| {
            now.checked_duration_since(pending.created_at)
                .unwrap_or_default()
                < OPENROUTER_OAUTH_TTL
        });
        if sessions.len() >= OPENROUTER_PENDING_LIMIT {
            if let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, pending)| pending.created_at)
                .map(|(session_id, _)| session_id.clone())
            {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(session_id, session);
    }

    pub async fn get(&self, session_id: &str) -> Option<PendingOpenRouterOAuthSession> {
        self.sessions.read().await.get(session_id).cloned()
    }

    pub async fn begin_completion(
        &self,
        session_id: &str,
        max_age: Duration,
        now: Instant,
    ) -> Option<PendingOpenRouterOAuthSession> {
        let mut sessions = self.sessions.write().await;
        let fresh = sessions.get(session_id).is_some_and(|session| {
            now.checked_duration_since(session.created_at)
                .unwrap_or_default()
                < max_age
        });
        if !fresh {
            sessions.remove(session_id);
            return None;
        }
        let session = sessions.get_mut(session_id)?;
        if session.completing {
            return None;
        }
        session.completing = true;
        Some(session.clone())
    }

    pub async fn cancel(&self, session_id: &str) {
        self.sessions.write().await.remove(session_id);
    }

    pub async fn finish_if_active<T>(
        &self,
        session_id: &str,
        commit: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let mut sessions = self.sessions.write().await;
        let active = sessions.get(session_id).is_some_and(|session| {
            session.completing
                && Instant::now()
                    .checked_duration_since(session.created_at)
                    .unwrap_or_default()
                    < OPENROUTER_OAUTH_TTL
        });
        if !active {
            sessions.remove(session_id);
            return Err(rushdino_common::AppError::Validation(
                "OpenRouter connect session was cancelled or expired. Start again.".into(),
            ));
        }
        let result = commit();
        sessions.remove(session_id);
        result
    }
}

impl PendingOAuthStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub async fn insert(&self, session_id: String, session: PendingOAuthSession) {
        self.sessions.write().await.insert(session_id, session);
    }

    pub async fn get(&self, session_id: &str) -> Option<PendingOAuthSession> {
        self.sessions.read().await.get(session_id).cloned()
    }

    /// The session whose sign-in was started with OAuth `state`.
    pub async fn find_by_state(&self, state: &str) -> Option<String> {
        self.sessions
            .read()
            .await
            .iter()
            .find(|(_, session)| session.state == state)
            .map(|(id, _)| id.clone())
    }

    pub async fn is_empty(&self) -> bool {
        self.sessions.read().await.is_empty()
    }

    pub async fn record_outcome(&self, session_id: String, outcome: OAuthOutcome) {
        let mut outcomes = self.outcomes.write().await;
        let now = Instant::now();
        outcomes.retain(|_, (_, at)| now.duration_since(*at) < OUTCOME_TTL);
        outcomes.insert(session_id, (outcome, now));
    }

    pub async fn outcome(&self, session_id: &str) -> Option<OAuthOutcome> {
        let outcomes = self.outcomes.read().await;
        outcomes
            .get(session_id)
            .filter(|(_, at)| at.elapsed() < OUTCOME_TTL)
            .map(|(outcome, _)| outcome.clone())
    }

    pub async fn take_if_fresh(
        &self,
        session_id: &str,
        max_age: std::time::Duration,
        now: Instant,
    ) -> Option<PendingOAuthSession> {
        let mut sessions = self.sessions.write().await;
        let session = sessions.get(session_id)?.clone();
        if now.duration_since(session.created_at) > max_age {
            sessions.remove(session_id);
            return None;
        }
        sessions.remove(session_id)
    }
}

#[derive(Clone)]
pub struct AppState {
    pub(crate) background_workers: Arc<tokio::sync::OnceCell<()>>,
    pub(crate) conversation_feed_epoch: uuid::Uuid,
    pub(crate) conversation_event_slots: Arc<tokio::sync::Semaphore>,
    pub(crate) host_metrics: Arc<crate::host_metrics::HostMetricsCollector>,
    pub(crate) openrouter_catalog: Arc<crate::openrouter_catalog::OpenRouterCatalog>,
    pub(crate) opencode_catalog: Arc<crate::opencode_catalog::OpenCodeCatalog>,
    pub(crate) vercel_catalog: Arc<crate::vercel_catalog::VercelCatalog>,
    pub(crate) dictation_slots: Arc<tokio::sync::Semaphore>,
    pub runtime: Arc<RuntimeState>,
    pub start_time: Instant,
    /// Path to config.toml — used by config API routes for read/write.
    pub config_path: PathBuf,
    /// Path to credentials.toml — used by config API routes for read/write.
    pub credentials_path: PathBuf,
    /// Session-scoped input request gate for interactive question/form tools.
    pub input_gate: Arc<InputRequestGate>,
    /// The operator's HMAC secret; operator authentication is always on (ADR 0063).
    pub hmac_auth: Arc<HmacAuthState>,
    /// Launch tokens and signed browser sessions of the web listener.
    pub browser_sessions: Arc<BrowserSessions>,
    pub operator: Arc<crate::operator::OperatorIdentity>,
    pub commands: Arc<crate::commands::CommandService>,
    /// Per-endpoint rate limiters — `None` when rate limiting is disabled.
    pub rate_limiters: Option<Arc<EndpointLimiters>>,
    /// SQLite-backed runtime logs store.
    pub runtime_logs: Arc<RuntimeLogStore>,
    /// Temporary OAuth PKCE sessions for UI-driven headless login.
    pub pending_oauth: Arc<PendingOAuthStore>,
    pub pending_openrouter_oauth: Arc<PendingOpenRouterOAuthStore>,
    pub(crate) oauth_callback: Arc<crate::oauth_callback::OAuthCallback>,
    openrouter_oauth_endpoint: Arc<RwLock<String>>,
    /// MCP server manager — manages connections and discovered tools.
    pub mcp_manager: Arc<McpManager>,
    /// Per-bot Telegram Bot API connections and long-poll workers.
    pub telegram: Arc<crate::telegram::TelegramManager>,
}

/// The application composes the chat runtime with its owners.
pub struct AppStateConfig {
    pub runtime: Arc<RuntimeState>,
    pub operator: Arc<crate::operator::OperatorIdentity>,
    pub input_gate: Arc<InputRequestGate>,
    pub hmac_auth: Arc<HmacAuthState>,
    pub commands: Arc<crate::commands::CommandService>,
    pub rate_limiters: Option<Arc<EndpointLimiters>>,
    pub runtime_logs: Arc<RuntimeLogStore>,
    pub pending_oauth: Arc<PendingOAuthStore>,
    pub mcp_manager: Arc<McpManager>,
}

impl AppState {
    pub fn new(cfg: AppStateConfig) -> Self {
        Self {
            background_workers: Arc::new(tokio::sync::OnceCell::new()),
            conversation_feed_epoch: uuid::Uuid::new_v4(),
            conversation_event_slots: Arc::new(tokio::sync::Semaphore::new(32)),
            host_metrics: Arc::new(crate::host_metrics::HostMetricsCollector::default()),
            openrouter_catalog: Arc::new(crate::openrouter_catalog::OpenRouterCatalog::new(
                cfg.runtime.config().data_dir.clone(),
            )),
            vercel_catalog: Arc::new(crate::vercel_catalog::VercelCatalog::new(
                cfg.runtime.config().data_dir.clone(),
            )),
            opencode_catalog: Arc::new(crate::opencode_catalog::OpenCodeCatalog::new(
                cfg.runtime.config().data_dir.clone(),
                cfg.runtime.config().opencode_metadata_url.clone(),
            )),
            config_path: cfg.runtime.config_path().to_path_buf(),
            credentials_path: cfg.runtime.credentials_path().to_path_buf(),
            operator: cfg.operator,
            runtime: cfg.runtime,
            start_time: Instant::now(),
            dictation_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            input_gate: cfg.input_gate,
            browser_sessions: Arc::new(BrowserSessions::new(&cfg.hmac_auth.secret)),
            hmac_auth: cfg.hmac_auth,
            commands: cfg.commands,
            rate_limiters: cfg.rate_limiters,
            runtime_logs: cfg.runtime_logs,
            pending_oauth: cfg.pending_oauth,
            pending_openrouter_oauth: PendingOpenRouterOAuthStore::new(),
            oauth_callback: Arc::default(),
            openrouter_oauth_endpoint: Arc::new(RwLock::new(
                rushdino_auth::oauth_pkce::openrouter::TOKEN_URL.to_owned(),
            )),
            mcp_manager: cfg.mcp_manager,
            telegram: Arc::new(crate::telegram::TelegramManager::new()),
        }
    }

    /// Only the integration-test executable opts in; production startup keeps its quotas.
    #[cfg(feature = "test-support")]
    pub fn with_relaxed_limits_for_tests(mut self) -> Self {
        use rushdino_security::rate_limit::IpRateLimiter;
        self.rate_limiters = Some(Arc::new(EndpointLimiters {
            chat: IpRateLimiter::new(100, 200),
            conversations: IpRateLimiter::new(200, 200),
        }));
        self
    }

    /// Keeps the fixture evaluator local to this runtime, including engine refreshes.
    #[cfg(feature = "test-support")]
    pub async fn set_jev_for_tests(&self, client: rushdino_common::jev::JevClient) -> Result<()> {
        self.runtime.test_jev.store(Some(Arc::new(client)));
        crate::refresh_engine_provider(self).await
    }

    /// Points the sign-in callback at `port` instead of the provider's registered one.
    pub fn set_oauth_callback_port_for_tests(&self, port: u16) {
        self.oauth_callback.set_port_for_tests(port);
    }

    #[cfg(feature = "test-support")]
    pub async fn set_telegram_api_base_for_tests(&self, base: &str) {
        self.telegram.set_api_base_for_tests(base).await;
    }

    pub async fn set_openrouter_oauth_endpoint_for_tests(&self, endpoint: &str) {
        *self.openrouter_oauth_endpoint.write().await = endpoint.to_owned();
    }

    pub(crate) async fn openrouter_oauth_endpoint(&self) -> String {
        self.openrouter_oauth_endpoint.read().await.clone()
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
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rushdino_auth::oauth_pkce::PendingOAuthLogin;

    use super::{PendingOAuthSession, PendingOAuthStore};

    fn pending_login() -> PendingOAuthLogin {
        PendingOAuthLogin {
            verifier: "verifier".to_owned(),
            state: "state".to_owned(),
            auth_url: "https://example.test/oauth".to_owned(),
        }
    }

    #[tokio::test]
    async fn pending_oauth_store_takes_fresh_sessions_and_drops_expired_ones() {
        for (case, age_secs, fresh) in [("fresh", 0, true), ("expired", 301, false)] {
            let store = PendingOAuthStore::new();
            let created_at = std::time::Instant::now();
            store
                .insert(
                    "session-1".to_owned(),
                    PendingOAuthSession::from_login(
                        "profile-1".to_owned(),
                        pending_login(),
                        created_at,
                    ),
                )
                .await;

            let session = store
                .take_if_fresh(
                    "session-1",
                    Duration::from_secs(300),
                    created_at + Duration::from_secs(age_secs),
                )
                .await;

            assert_eq!(
                session.map(|session| session.profile_id).as_deref(),
                fresh.then_some("profile-1"),
                "{case}"
            );
            assert!(store.get("session-1").await.is_none(), "{case}: removed");
        }
    }
}
