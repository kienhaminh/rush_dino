use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Instant};

use rushdino_security::rate_limit::EndpointLimiters;
use tokio::sync::RwLock;

use crate::approval_gate::ApprovalGate;
use crate::chat_broadcast::ChatBroadcastHub;
use crate::input_request_gate::InputRequestGate;
use crate::mcp_manager::McpManager;
use crate::middleware::HmacAuthState;
use crate::runtime_log_store::RuntimeLogStore;
use crate::runtime_state::{RuntimeState, RuntimeStatus};
use crate::secret_vault::SharedSecretVault;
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

#[derive(Default)]
pub struct PendingOAuthStore {
    sessions: RwLock<HashMap<String, PendingOAuthSession>>,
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
    pub(crate) dictation_slots: Arc<tokio::sync::Semaphore>,
    pub runtime: Arc<RuntimeState>,
    pub start_time: Instant,
    /// Path to config.toml — used by config API routes for read/write.
    pub config_path: PathBuf,
    /// Path to credentials.toml — used by config API routes for read/write.
    pub credentials_path: PathBuf,
    /// Session-scoped tool approval gate for dangerous tool commands.
    pub gate: Arc<ApprovalGate>,
    /// Session-scoped input request gate for interactive question/form tools.
    pub input_gate: Arc<InputRequestGate>,
    /// HMAC authentication state — `None` when auth is disabled.
    pub hmac_auth: Option<Arc<HmacAuthState>>,
    pub orchestration: Arc<crate::orchestration::OrchestrationService>,
    pub commands: Arc<crate::commands::CommandService>,
    /// Per-endpoint rate limiters — `None` when rate limiting is disabled.
    pub rate_limiters: Option<Arc<EndpointLimiters>>,
    /// SQLite-backed runtime logs store.
    pub runtime_logs: Arc<RuntimeLogStore>,
    /// Broadcast hub for server-originated chat and log events.
    pub chat_broadcast: Arc<ChatBroadcastHub>,
    /// Temporary OAuth PKCE sessions for UI-driven headless login.
    pub pending_oauth: Arc<PendingOAuthStore>,
    /// MCP server manager — manages connections and discovered tools.
    pub mcp_manager: Arc<McpManager>,
    /// In-memory vault for sensitive values collected via secret input fields.
    /// Agent receives opaque tokens; real values are resolved server-side before execution.
    pub secret_vault: SharedSecretVault,
}

/// All services needed to construct an `AppState`.
pub struct AppStateConfig {
    pub runtime: Arc<RuntimeState>,
    pub config_path: PathBuf,
    pub credentials_path: PathBuf,
    pub gate: Arc<ApprovalGate>,
    pub input_gate: Arc<InputRequestGate>,
    pub hmac_auth: Option<Arc<HmacAuthState>>,
    pub orchestration: Arc<crate::orchestration::OrchestrationService>,
    pub commands: Arc<crate::commands::CommandService>,
    pub rate_limiters: Option<Arc<EndpointLimiters>>,
    pub runtime_logs: Arc<RuntimeLogStore>,
    pub chat_broadcast: Arc<ChatBroadcastHub>,
    pub pending_oauth: Arc<PendingOAuthStore>,
    pub mcp_manager: Arc<McpManager>,
    pub secret_vault: SharedSecretVault,
}

impl AppState {
    pub fn new(cfg: AppStateConfig) -> Self {
        Self {
            runtime: cfg.runtime,
            start_time: Instant::now(),
            dictation_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            config_path: cfg.config_path,
            credentials_path: cfg.credentials_path,
            gate: cfg.gate,
            input_gate: cfg.input_gate,
            hmac_auth: cfg.hmac_auth,
            orchestration: cfg.orchestration,
            commands: cfg.commands,
            rate_limiters: cfg.rate_limiters,
            runtime_logs: cfg.runtime_logs,
            chat_broadcast: cfg.chat_broadcast,
            pending_oauth: cfg.pending_oauth,
            mcp_manager: cfg.mcp_manager,
            secret_vault: cfg.secret_vault,
        }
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

    pub fn knowledge_graph(&self) -> Option<Arc<rushdino_knowledge_graph::KnowledgeGraphService>> {
        self.runtime.knowledge_graph()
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
    async fn pending_oauth_store_returns_fresh_session() {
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
            .take_if_fresh("session-1", Duration::from_secs(300), created_at)
            .await
            .expect("fresh session should exist");

        assert_eq!(session.profile_id, "profile-1");
        assert!(store.get("session-1").await.is_none());
    }

    #[tokio::test]
    async fn pending_oauth_store_expires_old_session() {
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
                created_at + Duration::from_secs(301),
            )
            .await;

        assert!(session.is_none());
        assert!(store.get("session-1").await.is_none());
    }
}
