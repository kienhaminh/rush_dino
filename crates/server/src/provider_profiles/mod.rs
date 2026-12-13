//! Provider profile management, catalog loading, and OAuth domain helpers.

pub(crate) mod openrouter_oauth;
pub(crate) mod subscription_oauth;

use std::{collections::HashSet, sync::Arc};

use axum::http::header::HeaderName;
use rushdino_common::{
    config::{AuthMethod, NewProfile, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::ModelInfo;
use serde::Deserialize;

use crate::{config_store::ConfigWriteGuard, state::AppState};

pub(crate) const MODEL_SOURCE_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-model-source");
pub(crate) const REMOTE_VERIFIED_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-remote-verified");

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
        Provider::Antigravity => Ok(()),
    }
}

pub(crate) fn sync_gateway_profile(state: &AppState, profile: &ProviderProfile) {
    let is_gateway = matches!(
        profile.provider_kind,
        Provider::OpenRouter | Provider::Vercel | Provider::OpenCode
    );
    if !is_gateway {
        return;
    }
    let state = state.clone();
    let profile = profile.clone();
    tokio::spawn(async move {
        let force = profile.provider_kind == Provider::OpenCode;
        if state.catalogs().models(&profile, force).await.is_ok()
            && profile.provider_kind == Provider::OpenCode
        {
            // The engine's route table is read from the cache, so rebuild it after a sync.
            let _ = crate::refresh_engine_provider(&state).await;
        }
    });
}

pub(crate) fn load_profile_catalog(
    config: &AppConfig,
    profile_id: &str,
) -> Result<(ProviderProfile, Vec<ModelInfo>)> {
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

pub(crate) fn require_gateway_api_key_auth(
    kind: &Provider,
    auth_method: &AuthMethod,
) -> Result<()> {
    let key_only = match kind {
        Provider::OpenRouter => Some("OpenRouter"),
        Provider::OpenCode => Some("OpenCode"),
        Provider::Vercel => Some("Vercel AI Gateway"),
        Provider::OpenAI | Provider::Anthropic | Provider::Antigravity => None,
    };
    if let Some(name) = key_only.filter(|_| *auth_method != AuthMethod::ApiKey) {
        return Err(AppError::Validation(format!(
            "{name} requires API-key authentication"
        )));
    }
    Ok(())
}

pub(crate) fn save_config_and_credentials(
    guard: &ConfigWriteGuard<'_>,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    let credentials_existed = guard.credentials_path().exists();
    let original_credentials = if credentials_existed {
        Some(guard.load_credentials()?)
    } else {
        None
    };
    guard.save_credentials(credentials)?;
    if let Err(error) = guard.save_config(config) {
        restore_credentials(guard, original_credentials.as_ref(), credentials_existed);
        return Err(error);
    }
    Ok(())
}

fn restore_credentials(
    guard: &ConfigWriteGuard<'_>,
    original: Option<&CredentialsConfig>,
    existed: bool,
) {
    match original {
        Some(creds) => {
            if let Err(error) = guard.save_credentials(creds) {
                tracing::error!(%error, "failed to restore credentials after profile save failure");
            }
        }
        None if !existed => {
            if let Err(error) = std::fs::remove_file(guard.credentials_path()) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::error!(%error, "failed to remove credentials after profile save failure");
                }
            }
        }
        None => {}
    }
}

pub(crate) async fn mutate_profiles<T>(
    state: &AppState,
    mutate: impl FnOnce(&mut AppConfig, &mut CredentialsConfig) -> Result<T>,
) -> Result<T> {
    let guard = state.config_store().lock_write().await?;
    let mut config = guard.load_config()?;
    let mut credentials = guard.load_credentials()?;

    let result = mutate(&mut config, &mut credentials)?;

    save_config_and_credentials(&guard, &config, &credentials)?;
    state.runtime.update_redactor(&credentials);
    state.runtime.update_config(Arc::new(config));
    drop(guard);

    let _ = crate::refresh_engine_provider(state).await;

    Ok(result)
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub name: String,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

/// The saved profiles, without [`leftover_sign_ins`].
pub(crate) fn list_profiles(state: &AppState) -> Result<Vec<ProviderProfile>> {
    let mut profiles = state.config_store().load_config()?.profiles;
    let credentials = state.config_store().load_credentials_cached()?;
    let leftovers = leftover_sign_ins(&profiles, &credentials);
    profiles.retain(|p| !leftovers.contains(&p.id));
    Ok(profiles)
}

/// The access token a sign-in profile holds, if it was ever signed in.
pub(crate) fn saved_access_token<'a>(
    credentials: &'a CredentialsConfig,
    profile_id: &str,
) -> Option<&'a str> {
    credentials
        .profiles
        .get(profile_id)
        .and_then(|secrets| secrets.access_token.as_deref())
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

/// Sign-in profiles never signed in while another profile of the same provider is: a leftover,
/// such as one carried over from another machine, and not a second account. Lists leave them
/// out, and a new sign-in never lands on one.
pub(crate) fn leftover_sign_ins(
    profiles: &[ProviderProfile],
    credentials: &CredentialsConfig,
) -> HashSet<String> {
    let signed_in = |p: &ProviderProfile| {
        p.auth_method == AuthMethod::OAuth && saved_access_token(credentials, &p.id).is_some()
    };
    profiles
        .iter()
        .filter(|p| p.auth_method == AuthMethod::OAuth && !signed_in(p))
        .filter(|p| {
            profiles
                .iter()
                .any(|other| other.provider_kind == p.provider_kind && signed_in(other))
        })
        .map(|p| p.id.clone())
        .collect()
}

pub(crate) async fn create_profile(
    state: &AppState,
    payload: NewProfile,
) -> Result<ProviderProfile> {
    payload.validate()?;
    let profile = mutate_profiles(state, |config, credentials| {
        let profile = payload.add_to(uuid::Uuid::new_v4().to_string(), config, credentials);
        validate_base_url(&profile)?;

        // The first OpenAI connection added to a home with no saved preference becomes Auto's.
        if profile.provider_kind == Provider::OpenAI
            && config.chat_model_choice.is_none()
            && !config
                .profiles
                .iter()
                .any(|other| other.id != profile.id && other.provider_kind == Provider::OpenAI)
        {
            config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
                profile_id: profile.id.clone(),
                model: crate::provider_runtime::DEFAULT_MAIN_MODEL.to_owned(),
            });
        }

        Ok(profile)
    })
    .await?;

    sync_gateway_profile(state, &profile);
    Ok(profile)
}

pub(crate) async fn update_profile(
    state: &AppState,
    id: &str,
    payload: UpdateProfileRequest,
) -> Result<ProviderProfile> {
    let updated_profile = mutate_profiles(state, |config, credentials| {
        let profile = config
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::Validation(format!("Profile not found: {id}")))?;

        require_gateway_api_key_auth(&profile.provider_kind, &payload.auth_method)?;
        profile
            .provider_kind
            .check_connection(&payload.auth_method)
            .map_err(AppError::Validation)?;

        profile.name = payload.name;
        profile.auth_method = payload.auth_method;
        profile.base_url = payload.base_url;

        if let Some(api_key) = payload.api_key {
            let mut secrets = credentials
                .profiles
                .entry(id.to_owned())
                .or_default()
                .clone();
            if api_key.is_empty() {
                secrets.api_key = None;
            } else {
                secrets.api_key = Some(api_key);
            }
            credentials.profiles.insert(id.to_owned(), secrets);
        }

        let updated_profile = profile.clone();
        validate_base_url(&updated_profile)?;
        Ok(updated_profile)
    })
    .await?;

    sync_gateway_profile(state, &updated_profile);
    Ok(updated_profile)
}

pub(crate) async fn delete_profile(state: &AppState, id: &str) -> Result<()> {
    mutate_profiles(state, |config, credentials| {
        config.fallback_profile_ids.retain(|fid| fid != id);
        config.profiles.retain(|p| p.id != id);
        if config
            .chat_model_choice
            .as_ref()
            .is_some_and(|choice| choice.profile_id == id)
        {
            config.chat_model_choice = None;
        }
        credentials.profiles.remove(id);
        Ok(())
    })
    .await
}

#[derive(serde::Serialize)]
pub(crate) struct CatalogModel {
    #[serde(flatten)]
    model: ModelInfo,
    reasoning_efforts: Vec<rushdino_providers::types::ThinkingLevel>,
}

pub(crate) fn visible_model(id: &str) -> bool {
    let name = id.rsplit('/').next().unwrap_or(id);
    let Some(prefix) = name.get(..4) else {
        return true;
    };
    if !prefix.eq_ignore_ascii_case("gpt-") {
        return true;
    }
    let version = &name[4..];
    let major_end = version.bytes().take_while(u8::is_ascii_digit).count();
    let Ok(major) = version[..major_end].parse::<u64>() else {
        return true;
    };
    if major != 5 {
        return major > 5;
    }
    let Some(minor) = version[major_end..].strip_prefix('.') else {
        return false;
    };
    let minor_end = minor.bytes().take_while(u8::is_ascii_digit).count();
    minor[..minor_end].parse::<u64>().map_or(true, |n| n >= 6)
}

pub(crate) fn build_catalog_models(
    profile: &ProviderProfile,
    models: Vec<ModelInfo>,
) -> Vec<CatalogModel> {
    models
        .into_iter()
        .filter(|model| visible_model(&model.id))
        .map(|model| {
            let reasoning_efforts = if model.is_reasoning == Some(true) {
                rushdino_providers::catalog::reasoning_efforts(&profile.provider_kind, &model.id)
            } else {
                Vec::new()
            };
            CatalogModel {
                model,
                reasoning_efforts,
            }
        })
        .collect()
}
