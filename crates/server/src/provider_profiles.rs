//! Provider profile resolution, OAuth sign-in completion, and catalog loading.

use std::time::{Duration, Instant};

use axum::http::header::HeaderName;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, Result,
};
use rushdino_providers::types::ModelInfo;

use crate::state::{AppState, OAuthOutcome, PendingOAuthSession, PendingOAuthStore};

pub(crate) const OAUTH_PENDING_TTL: Duration = Duration::from_secs(300);

pub(crate) const MODEL_SOURCE_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-model-source");
pub(crate) const REMOTE_VERIFIED_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-remote-verified");

pub(crate) fn profile_supports_oauth_connect(profile: &ProviderProfile) -> bool {
    profile.auth_method == AuthMethod::OAuth
        && rushdino_auth::supports_sign_in(&profile.provider_kind)
}

pub(crate) fn validate_base_url(profile: &ProviderProfile) -> Result<()> {
    match profile.provider_kind {
        Provider::OpenRouter => crate::openrouter_catalog::base_url(profile).map(drop),
        Provider::Vercel => crate::vercel_catalog::base_url(profile).map(drop),
        Provider::OpenCode => {
            rushdino_providers::opencode::resolve_base_url(profile.base_url.as_deref()).map(drop)
        }
        Provider::OpenAI | Provider::Anthropic => profile
            .sign_in_endpoint()
            .map(drop)
            .map_err(AppError::Validation),
    }
}

pub(crate) fn sync_openrouter_profile(state: &AppState, profile: &ProviderProfile) {
    if profile.provider_kind == Provider::OpenRouter {
        let catalog = state.openrouter_catalog.clone();
        let profile = profile.clone();
        tokio::spawn(async move {
            let _ = catalog.models(&profile, false).await;
        });
    }
    if profile.provider_kind == Provider::Vercel {
        let catalog = state.vercel_catalog.clone();
        let profile = profile.clone();
        tokio::spawn(async move {
            let _ = catalog.models(&profile, false).await;
        });
    }
    if profile.provider_kind == Provider::OpenCode {
        let state = state.clone();
        let profile = profile.clone();
        tokio::spawn(async move {
            // The engine's route table is read from the cache, so rebuild it after a sync.
            if state.opencode_catalog.models(&profile, true).await.is_ok() {
                let _ = crate::refresh_engine_provider(&state).await;
            }
        });
    }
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

pub(crate) async fn consume_pending_oauth_session(
    store: &PendingOAuthStore,
    session_id: &str,
    max_age: Duration,
    now: Instant,
) -> Result<PendingOAuthSession> {
    store
        .take_if_fresh(session_id, max_age, now)
        .await
        .ok_or_else(|| {
            AppError::Validation("OAuth session expired or was not found. Start again.".into())
        })
}

/// Exchanges the redirect of pending sign-in `session_id`, pasted or received at the local
/// callback, and records how it ended for the web to read.
pub(crate) async fn finish_oauth_sign_in(
    state: &AppState,
    session_id: &str,
    redirect: &str,
) -> Result<()> {
    let result = async {
        let config = AppConfig::load_from_path(&state.config_path)?;
        let pending = consume_pending_oauth_session(
            &state.pending_oauth,
            session_id,
            OAUTH_PENDING_TTL,
            Instant::now(),
        )
        .await?;
        let profile = get_oauth_profile(&config, &pending.profile_id)?;
        let login = rushdino_auth::oauth_pkce::PendingOAuthLogin {
            verifier: pending.verifier,
            state: pending.state,
            auth_url: pending.auth_url,
        };
        rushdino_auth::complete(&profile, &login, redirect, &state.credentials_path).await?;
        crate::provider_connections::clear(&config.data_dir, &profile.id).await;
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
        .record_outcome(session_id.to_owned(), outcome)
        .await;
    result
}

/// The provider kind a legacy pseudo id names: `openai` or `anthropic`, from before profiles,
/// which stands for the first signed-in account of that kind.
pub(crate) fn legacy_profile_kind(profile_id: &str) -> Option<Provider> {
    if profile_id.eq_ignore_ascii_case("openai") {
        Some(Provider::OpenAI)
    } else if profile_id.eq_ignore_ascii_case("anthropic") {
        Some(Provider::Anthropic)
    } else {
        None
    }
}

pub(crate) fn load_profile_catalog(
    config: &AppConfig,
    profile_id: &str,
) -> Result<(ProviderProfile, Vec<ModelInfo>)> {
    if let Some(kind) = legacy_profile_kind(profile_id) {
        let profile = ProviderProfile {
            id: profile_id.to_ascii_lowercase(),
            name: kind.display_name().to_owned(),
            provider_kind: kind.clone(),
            auth_method: AuthMethod::OAuth,
            base_url: None,
        };
        return Ok((
            profile,
            rushdino_providers::catalog::get_static_models(kind),
        ));
    }
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", profile_id)))?;

    let defaults = if profile.provider_kind == Provider::OpenRouter {
        crate::openrouter_catalog::cached_models(&config.data_dir, &profile)
    } else if profile.provider_kind == Provider::OpenCode {
        crate::opencode_catalog::cached_models(&config.data_dir, &profile)
    } else if profile.provider_kind == Provider::Vercel {
        crate::vercel_catalog::cached_models(&config.data_dir, &profile)
    } else {
        rushdino_providers::catalog::get_static_models(profile.provider_kind.clone())
    };

    Ok((profile, defaults))
}
