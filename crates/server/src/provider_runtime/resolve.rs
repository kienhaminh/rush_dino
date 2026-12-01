use std::path::Path;

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};

use super::{config::provider_config_from_profile, ResolvedRuntimeProvider};

use rushdino_providers::catalog::DEFAULT_ANTHROPIC_MODEL;
pub(crate) use rushdino_providers::catalog::DEFAULT_MAIN_MODEL;

pub(crate) async fn resolve_default_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<ResolvedRuntimeProvider> {
    let saved_profile = config
        .chat_model_choice
        .as_ref()
        .map(|choice| choice.profile_id.as_str());
    if let Some(saved) = config.profiles.iter().find(|profile| {
        Some(profile.id.as_str()) == saved_profile && profile.provider_kind == Provider::OpenAI
    }) {
        // A saved API-key choice fails; it never falls through to another account.
        saved.require_usable()?;
        if saved.is_test_mock() {
            return Ok(ResolvedRuntimeProvider {
                profile_id: saved.id.clone(),
                provider_kind: Provider::OpenAI,
                provider_config: provider_config_from_profile(
                    config,
                    credentials,
                    credentials_path,
                    saved,
                    DEFAULT_MAIN_MODEL,
                )
                .await?,
            });
        }
        if !is_official_openai_endpoint(saved.base_url.as_deref()) {
            return Err(AppError::Provider(format!(
                "Custom OpenAI provider '{}' cannot run the default model",
                saved.name
            )));
        }
    }
    let profiles = config
        .profiles
        .iter()
        .filter(|profile| Some(profile.id.as_str()) == saved_profile)
        .chain(
            config
                .profiles
                .iter()
                .filter(|profile| Some(profile.id.as_str()) != saved_profile),
        );
    for profile in profiles {
        // A test build's loopback mock stands in for an official sign-in account.
        if profile.provider_kind != Provider::OpenAI
            || !(is_official_openai_endpoint(profile.base_url.as_deref()) || profile.is_test_mock())
        {
            continue;
        }
        match provider_config_from_profile(
            config,
            credentials,
            credentials_path,
            profile,
            DEFAULT_MAIN_MODEL,
        )
        .await
        {
            Ok(provider_config) => {
                return Ok(ResolvedRuntimeProvider {
                    profile_id: profile.id.clone(),
                    provider_kind: Provider::OpenAI,
                    provider_config,
                })
            }
            Err(error) => {
                tracing::info!(profile_id = %profile.id, %error, "OpenAI profile unavailable; trying the next")
            }
        }
    }
    if let Some(resolved) = first_signed_in(
        config,
        credentials,
        credentials_path,
        Provider::OpenAI,
        Some(DEFAULT_MAIN_MODEL),
        None,
    )
    .await
    {
        return Ok(resolved);
    }
    Err(AppError::Provider(
        "Connect an OpenAI provider to use the default model".to_owned(),
    ))
}

pub async fn resolve_selected_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) else {
        return resolve_profile_provider(config, credentials, credentials_path, profile_id).await;
    };
    let (profile, mut catalog) =
        crate::provider_profiles::load_profile_catalog(config, profile_id)?;
    let listed = |catalog: &[rushdino_providers::types::ModelInfo]| {
        catalog.iter().any(|entry| entry.id == model)
    };
    if !listed(&catalog) {
        catalog = match profile.provider_kind {
            Provider::OpenRouter => {
                crate::openrouter_catalog::OpenRouterCatalog::new(config.data_dir.clone())
                    .models(&profile, false)
                    .await?
                    .models
            }
            Provider::Vercel => {
                crate::vercel_catalog::VercelCatalog::new(config.data_dir.clone())
                    .models(&profile, false)
                    .await?
                    .models
            }
            Provider::OpenCode => {
                crate::opencode_catalog::OpenCodeCatalog::new(
                    config.data_dir.clone(),
                    config.opencode_metadata_url.clone(),
                )
                .models(&profile, false)
                .await?
                .models
            }
            _ => catalog,
        };
    }
    if !listed(&catalog) && !profile.is_test_mock() {
        return Err(AppError::Validation(format!(
            "Model '{model}' is unavailable for this provider"
        )));
    }
    resolve_profile_model(config, credentials, credentials_path, profile_id, model).await
}

/// The provider `profile_id` names, running the model Main chat picked for it.
async fn resolve_profile_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
) -> Result<ResolvedRuntimeProvider> {
    resolve_profile(config, credentials, credentials_path, profile_id, None).await
}

/// The provider `profile_id` names, running `model`; the caller has checked the catalog.
async fn resolve_profile_model(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
    model: &str,
) -> Result<ResolvedRuntimeProvider> {
    resolve_profile(
        config,
        credentials,
        credentials_path,
        profile_id,
        Some(model),
    )
    .await
}

async fn resolve_profile(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    if let Some(kind) = crate::provider_profiles::legacy_profile_kind(profile_id) {
        // The requested model, else a saved legacy choice's, runs on whichever account it falls to.
        let saved_model = model.or(config.chat_model_for(profile_id));
        if let Some(resolved) = first_signed_in(
            config,
            credentials,
            credentials_path,
            kind,
            model,
            saved_model,
        )
        .await
        {
            return Ok(resolved);
        }
    }
    let profile = require_profile(config, profile_id)?;
    let model = match model {
        Some(model) => model,
        None => profile_model(config, profile)?,
    };
    let provider_config =
        provider_config_from_profile(config, credentials, credentials_path, profile, model).await?;

    Ok(ResolvedRuntimeProvider {
        profile_id: profile.id.clone(),
        provider_kind: profile.provider_kind.clone(),
        provider_config,
    })
}

/// Explicit API selections remain valid; new OpenAI/Anthropic connections default to their flagship models.
pub(crate) fn profile_model<'a>(
    config: &'a AppConfig,
    profile: &ProviderProfile,
) -> Result<&'a str> {
    config
        .chat_model_for(&profile.id)
        .or(match profile.provider_kind {
            Provider::OpenAI => Some(DEFAULT_MAIN_MODEL),
            Provider::Anthropic => Some(DEFAULT_ANTHROPIC_MODEL),
            _ => None,
        })
        .ok_or_else(|| {
            AppError::Provider(format!(
                "Set a model for {} with `rushdino configure --model` first",
                profile.name
            ))
        })
}

fn require_profile<'a>(config: &'a AppConfig, profile_id: &str) -> Result<&'a ProviderProfile> {
    config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| AppError::Provider(format!("provider '{}' does not exist", profile_id)))
}

/// Whether an OpenAI `base_url` names the official endpoint, as the default model requires.
fn is_official_openai_endpoint(base_url: Option<&str>) -> bool {
    base_url
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .is_none_or(|url| {
            url.trim_end_matches('/')
                .eq_ignore_ascii_case("https://api.openai.com/v1")
        })
}

/// The first signed-in `kind` account with a Main chat model (its own, else `saved_model`),
/// running `model` or that one: what a legacy `openai` or `anthropic` id, and the default model
/// when no profile qualifies, fall to. API-key profiles are never used.
async fn first_signed_in(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    kind: Provider,
    model: Option<&str>,
    saved_model: Option<&str>,
) -> Option<ResolvedRuntimeProvider> {
    for profile in &config.profiles {
        if profile.provider_kind != kind || profile.auth_method != AuthMethod::OAuth {
            continue;
        }
        let Some(chosen) = config.chat_model_for(&profile.id).or(saved_model) else {
            continue;
        };
        let model = model.unwrap_or(chosen);
        match provider_config_from_profile(config, credentials, credentials_path, profile, model)
            .await
        {
            Ok(provider_config) => {
                return Some(ResolvedRuntimeProvider {
                    profile_id: profile.id.clone(),
                    provider_kind: kind,
                    provider_config,
                })
            }
            Err(error) => {
                tracing::info!(profile_id = %profile.id, %error, "signed-in profile unavailable; trying the next")
            }
        }
    }
    None
}
