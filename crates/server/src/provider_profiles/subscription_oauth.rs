//! Subscription OAuth domain helpers for OpenAI and Anthropic profiles.

use std::time::{Duration, Instant};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, Result,
};

use crate::{
    pending_oauth::{OAuthOutcome, PendingOAuthSession, PendingOAuthStore},
    state::AppState,
};

pub(crate) const OAUTH_PENDING_TTL: Duration = Duration::from_secs(300);

pub(crate) fn profile_supports_oauth_connect(profile: &ProviderProfile) -> bool {
    profile.auth_method == AuthMethod::OAuth
        && rushdino_auth::supports_sign_in(&profile.provider_kind)
}

/// Reuse the selected subscription when possible, never a leftover one. Serialize first-time
/// creation across desktops.
pub(crate) async fn ensure_profile(state: &AppState, provider_kind: Provider) -> Result<String> {
    let name = match provider_kind {
        Provider::OpenAI => "ChatGPT",
        Provider::Anthropic => "Claude",
        _ => return Err(AppError::Validation("Choose ChatGPT or Claude.".into())),
    };
    let guard = state.config_store().lock_write().await?;
    let mut config = guard.load_config()?;
    let leftovers = super::leftover_sign_ins(&config.profiles, &guard.load_credentials()?);
    let selected = config
        .chat_model_choice
        .as_ref()
        .map(|choice| choice.profile_id.as_str());
    let existing = config
        .profiles
        .iter()
        .filter(|p| {
            p.provider_kind == provider_kind
                && profile_supports_oauth_connect(p)
                && p.require_usable().is_ok()
                && !leftovers.contains(&p.id)
        })
        .min_by_key(|p| Some(p.id.as_str()) != selected);
    if let Some(profile) = existing {
        return Ok(profile.id.clone());
    }
    let id = uuid::Uuid::new_v4().to_string();
    config.profiles.push(ProviderProfile {
        id: id.clone(),
        provider_kind,
        name: name.to_owned(),
        auth_method: AuthMethod::OAuth,
        base_url: None,
    });
    guard.save_config(&config)?;
    state.runtime.update_config(std::sync::Arc::new(config));
    Ok(id)
}

pub(crate) fn get_oauth_profile(config: &AppConfig, profile_id: &str) -> Result<ProviderProfile> {
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", profile_id)))?;

    if !profile_supports_oauth_connect(&profile) {
        return Err(AppError::Validation(format!(
            "Profile '{}' does not support OAuth connect",
            profile.name
        )));
    }

    Ok(profile)
}

pub(crate) fn consume_pending_oauth_session(
    store: &PendingOAuthStore,
    session_id: &str,
    max_age: Duration,
    now: Instant,
) -> Result<PendingOAuthSession> {
    store
        .take_if_fresh(session_id, max_age, now)
        .ok_or_else(|| {
            AppError::Validation("OAuth session expired or was not found. Start again.".into())
        })
}

/// Exchanges the redirect of pending sign-in `session_id`, pasted or received at the local
/// callback, and records how it ended for the desktop client to read.
pub(crate) async fn finish_oauth_sign_in(
    state: &AppState,
    session_id: &str,
    redirect: &str,
) -> Result<()> {
    let result = async {
        let config = state.config_store().load_config()?;
        let pending = consume_pending_oauth_session(
            &state.pending_oauth,
            session_id,
            OAUTH_PENDING_TTL,
            Instant::now(),
        )?;
        let profile = get_oauth_profile(&config, &pending.profile_id)?;
        let login = rushdino_auth::oauth_pkce::PendingOAuthLogin {
            verifier: pending.verifier,
            state: pending.state,
            auth_url: pending.auth_url,
        };
        rushdino_auth::complete(&profile, &login, redirect, state.credentials_path()).await?;
        let credentials = state.config_store().load_credentials_with_env()?;
        state.runtime.update_redactor(&credentials);
        let _ = crate::refresh_engine_provider(state).await;
        Ok(())
    }
    .await;
    let outcome = match &result {
        Ok(()) => OAuthOutcome::Connected,
        Err(AppError::Validation(message)) => OAuthOutcome::Failed(message.clone()),
        Err(_) => OAuthOutcome::Failed("Sign-in didn't finish. Start again.".into()),
    };
    state
        .pending_oauth
        .record_outcome(session_id.to_owned(), outcome);
    result
}
