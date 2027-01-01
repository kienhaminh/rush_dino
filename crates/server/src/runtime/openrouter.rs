//! OpenRouter browser PKCE API-key issuance flow (produces a standard OpenRouter API key,
//! distinct from subscription OAuth sessions).
use std::{collections::HashMap, sync::RwLock, time::Instant};

use crate::auth::PendingOAuthLogin;
use rushdino_common::{
    AppError, Result,
    config::{AuthMethod, Provider as ProviderKind, ProviderProfile},
};
use serde::Serialize;
use uuid::Uuid;

use crate::{constants::OAUTH_SESSION_TTL, state::ProviderHub};

#[derive(Debug, Clone, Serialize)]
pub(crate) struct StartResult {
    pub session_id: String,
    pub profile_id: String,
    pub auth_url: String,
}

#[derive(Clone)]
struct PendingKeyExchange {
    profile: ProviderProfile,
    pending: PendingOAuthLogin,
    callback_url: String,
    created_at: Instant,
}

/// Manages in-flight OpenRouter PKCE key-issuance sessions until the callback exchanges for an API key.
#[derive(Default)]
pub struct OpenRouterAuth {
    sessions: RwLock<HashMap<String, PendingKeyExchange>>,
}

impl OpenRouterAuth {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn start(
        &self,
        providers: &ProviderHub,
        callback_url: &str,
        state: Option<&str>,
    ) -> Result<StartResult> {
        let cb = callback_url.trim();
        if cb.is_empty() {
            return Err(AppError::Validation(
                "callback_url must not be empty".into(),
            ));
        }
        let nonce = state
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let pending = crate::auth::start_openrouter(cb, &nonce)?;
        let profile = ensure_openrouter_profile(providers)?;
        let session_id = Uuid::new_v4().to_string();
        let auth_url = pending.auth_url.clone();
        let profile_id = profile.id.clone();

        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, s| s.created_at.elapsed() < OAUTH_SESSION_TTL * 2);
        guard.insert(
            session_id.clone(),
            PendingKeyExchange {
                profile,
                pending,
                callback_url: cb.to_owned(),
                created_at: Instant::now(),
            },
        );

        Ok(StartResult {
            session_id,
            profile_id,
            auth_url,
        })
    }

    pub async fn complete(
        &self,
        providers: &ProviderHub,
        session_id: &str,
        redirect_url: &str,
    ) -> Result<String> {
        let entry = {
            let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard.remove(session_id).ok_or_else(|| {
                AppError::NotFound(format!("openrouter auth session '{session_id}' not found"))
            })?;
            if entry.created_at.elapsed() >= OAUTH_SESSION_TTL {
                return Err(AppError::Validation(
                    "openrouter auth session expired".into(),
                ));
            }
            entry
        };

        let api_key = crate::auth::complete_openrouter(
            &entry.pending,
            &entry.callback_url,
            redirect_url,
            None,
        )
        .await?;
        providers.upsert_profile(entry.profile.clone(), Some(Some(api_key)), None)?;
        Ok(entry.profile.id)
    }
}

fn ensure_openrouter_profile(providers: &ProviderHub) -> Result<ProviderProfile> {
    let config = providers.config();
    if let Some(existing) = config
        .profiles
        .iter()
        .find(|p| p.provider_kind == ProviderKind::OpenRouter)
        .cloned()
    {
        return Ok(existing);
    }
    providers.upsert_profile(
        ProviderProfile {
            id: "openrouter".to_owned(),
            name: ProviderKind::OpenRouter.display_name().to_owned(),
            provider_kind: ProviderKind::OpenRouter,
            auth_method: AuthMethod::ApiKey,
            base_url: None,
        },
        None,
        None,
    )
}
