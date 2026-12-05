//! OpenRouter PKCE OAuth validation, start/complete orchestration, redirect parsing, and atomic profile persistence.

use std::{sync::Arc, time::Instant};

use rushdino_auth::oauth_pkce::PendingOAuthLogin;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppError, Result,
};
use serde::Serialize;

use crate::{
    config_store::ConfigWriteGuard,
    pending_oauth::{PendingOpenRouterOAuthSession, OPENROUTER_OAUTH_TTL},
    provider_profiles::{save_config_and_credentials, sync_gateway_profile},
    runtime_state::RuntimeState,
    state::AppState,
};

#[derive(Debug, Serialize)]
pub struct OpenRouterConnectStartOutcome {
    pub profile_id: String,
    pub session_id: String,
    pub auth_url: String,
}

#[derive(Debug, Serialize)]
pub struct OpenRouterConnectCompleteOutcome {
    pub status: &'static str,
    pub profile_id: String,
}

pub(crate) async fn start_openrouter_connect(
    state: &AppState,
    callback_url: String,
    oauth_state: String,
) -> Result<OpenRouterConnectStartOutcome> {
    let login = rushdino_auth::start_openrouter(&callback_url, &oauth_state)?;
    let profile_id = uuid::Uuid::new_v4().to_string();
    let session_id = uuid::Uuid::new_v4().to_string();
    let outcome = OpenRouterConnectStartOutcome {
        profile_id: profile_id.clone(),
        session_id: session_id.clone(),
        auth_url: login.auth_url.clone(),
    };
    state.pending_openrouter_oauth.insert(
        session_id,
        PendingOpenRouterOAuthSession {
            profile_id,
            verifier: login.verifier,
            state: login.state,
            callback_url,
            created_at: Instant::now(),
            completing: false,
        },
    );

    Ok(outcome)
}

pub(crate) async fn complete_openrouter_connect(
    state: &AppState,
    session_id: String,
    redirect_url: String,
) -> Result<OpenRouterConnectCompleteOutcome> {
    let pending = state
        .pending_openrouter_oauth
        .begin_completion(&session_id, OPENROUTER_OAUTH_TTL, Instant::now())
        .ok_or_else(|| {
            AppError::Validation(
                "OpenRouter OAuth session expired or was not found. Start again.".into(),
            )
        })?;

    let token_url = state.openrouter_oauth_endpoint().await;
    let auth_pending = PendingOAuthLogin {
        verifier: pending.verifier,
        state: pending.state,
        auth_url: String::new(),
    };
    let api_key = match rushdino_auth::complete_openrouter(
        &auth_pending,
        &pending.callback_url,
        &redirect_url,
        Some(&token_url),
    )
    .await
    {
        Ok(api_key) => api_key,
        Err(error) => {
            state.pending_openrouter_oauth.cancel(&session_id);
            return Err(error);
        }
    };

    let profile = ProviderProfile {
        id: pending.profile_id.clone(),
        name: "OpenRouter".into(),
        provider_kind: Provider::OpenRouter,
        auth_method: AuthMethod::ApiKey,
        base_url: None,
    };
    let guard = state.config_store().lock_write().await?;
    let _active = state.pending_openrouter_oauth.take_if_active(&session_id)?;
    persist_openrouter_profile(&guard, &state.runtime, &profile, api_key)?;
    drop(guard);

    let _ = crate::refresh_engine_provider(state).await;
    sync_gateway_profile(state, &profile);

    Ok(OpenRouterConnectCompleteOutcome {
        status: "connected",
        profile_id: profile.id,
    })
}

pub(crate) fn persist_openrouter_profile(
    guard: &ConfigWriteGuard<'_>,
    runtime: &RuntimeState,
    profile: &ProviderProfile,
    api_key: String,
) -> Result<()> {
    let mut config = guard.load_config()?;
    let mut credentials = guard.load_credentials()?;
    if config
        .profiles
        .iter()
        .any(|existing| existing.id == profile.id)
        || credentials.profiles.contains_key(&profile.id)
    {
        return Err(AppError::Conflict(
            "OpenRouter profile identifier already exists".into(),
        ));
    }

    config.profiles.push(profile.clone());
    credentials.profiles.insert(
        profile.id.clone(),
        ProfileSecrets {
            api_key: Some(api_key),
            ..ProfileSecrets::default()
        },
    );
    save_config_and_credentials(guard, &config, &credentials)?;
    runtime.update_redactor(&credentials);
    runtime.update_config(Arc::new(config));
    Ok(())
}
