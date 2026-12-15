//! Short-lived in-memory stores for pending subscription OAuth PKCE and OpenRouter OAuth sessions.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_auth::oauth_pkce::PendingOAuthLogin;
use rushdino_common::{AppError, Result};

use crate::pending_map::PendingExpiringMap;

/// How long a client can still read how a callback sign-in ended.
const OUTCOME_TTL: Duration = Duration::from_secs(600);
const OAUTH_PENDING_TTL: Duration = Duration::from_secs(300);
const OAUTH_PENDING_LIMIT: usize = 64;
const OPENROUTER_PENDING_LIMIT: usize = 128;
pub(crate) const OPENROUTER_OAUTH_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug)]
pub struct PendingOAuthSession {
    /// A new account lives only in this expiring session until the exchange succeeds.
    pub(crate) new_profile: Option<rushdino_common::config::ProviderProfile>,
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
            new_profile: None,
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

pub struct PendingOAuthStore {
    sessions: PendingExpiringMap<PendingOAuthSession>,
    pub(crate) outcomes: PendingExpiringMap<OAuthOutcome>,
}

impl Default for PendingOAuthStore {
    fn default() -> Self {
        Self {
            sessions: PendingExpiringMap::new(OAUTH_PENDING_TTL, OAUTH_PENDING_LIMIT),
            outcomes: PendingExpiringMap::new(OUTCOME_TTL, OAUTH_PENDING_LIMIT),
        }
    }
}

impl PendingOAuthStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn insert(&self, session_id: String, session: PendingOAuthSession) {
        let created_at = session.created_at;
        self.sessions.insert_at(session_id, session, created_at);
    }

    pub fn get(&self, session_id: &str) -> Option<PendingOAuthSession> {
        self.sessions
            .get_fresh(session_id, OAUTH_PENDING_TTL, Instant::now())
    }

    /// The session whose sign-in was started with OAuth `state`.
    pub fn find_by_state(&self, state: &str) -> Option<String> {
        self.sessions.find_key(|session| session.state == state)
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn record_outcome(&self, session_id: String, outcome: OAuthOutcome) {
        self.outcomes.insert(session_id, outcome);
    }

    pub fn outcome(&self, session_id: &str) -> Option<OAuthOutcome> {
        self.outcomes
            .get_fresh(session_id, OUTCOME_TTL, Instant::now())
    }

    pub fn take_if_fresh(
        &self,
        session_id: &str,
        max_age: Duration,
        now: Instant,
    ) -> Option<PendingOAuthSession> {
        self.sessions.take_if_fresh(session_id, max_age, now)
    }
}

#[derive(Clone, Debug)]
pub struct PendingOpenRouterOAuthSession {
    pub profile_id: String,
    pub verifier: String,
    pub state: String,
    pub callback_url: String,
    pub created_at: Instant,
    pub(crate) completing: bool,
}

pub struct PendingOpenRouterOAuthStore {
    sessions: PendingExpiringMap<PendingOpenRouterOAuthSession>,
}

impl Default for PendingOpenRouterOAuthStore {
    fn default() -> Self {
        Self {
            sessions: PendingExpiringMap::new(OPENROUTER_OAUTH_TTL, OPENROUTER_PENDING_LIMIT),
        }
    }
}

impl PendingOpenRouterOAuthStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn insert(&self, session_id: String, session: PendingOpenRouterOAuthSession) {
        let created_at = session.created_at;
        self.sessions.insert_at(session_id, session, created_at);
    }

    #[cfg(feature = "test-support")]
    pub fn get(&self, session_id: &str) -> Option<PendingOpenRouterOAuthSession> {
        self.sessions
            .get_fresh(session_id, OPENROUTER_OAUTH_TTL, Instant::now())
    }

    pub fn begin_completion(
        &self,
        session_id: &str,
        max_age: Duration,
        now: Instant,
    ) -> Option<PendingOpenRouterOAuthSession> {
        self.sessions
            .update_fresh(session_id, max_age, now, |session| {
                if session.completing {
                    return None;
                }
                session.completing = true;
                Some(session.clone())
            })
    }

    pub fn cancel(&self, session_id: &str) {
        let _ = self.sessions.remove(session_id);
    }

    /// Atomically removes and returns an active completing session without holding the map lock
    /// across disk I/O.
    pub fn take_if_active(&self, session_id: &str) -> Result<PendingOpenRouterOAuthSession> {
        self.sessions
            .take_if(
                session_id,
                OPENROUTER_OAUTH_TTL,
                Instant::now(),
                |session| session.completing,
            )
            .ok_or_else(|| {
                AppError::Validation(
                    "OpenRouter connect session was cancelled or expired. Start again.".into(),
                )
            })
    }
}

#[cfg(test)]
#[path = "pending_oauth_tests.rs"]
mod tests;
