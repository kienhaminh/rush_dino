use std::path::Path;

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::{AnthropicAuth, OpenAIAuth, ProviderConfig};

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
    if let Some(profile) = config.profiles.iter().find(|profile| {
        Some(profile.id.as_str()) == saved_profile
            && profile.provider_kind == Provider::OpenAI
            && !rushdino_providers::is_official_openai_base_url(profile.base_url.as_deref())
    }) {
        if profile.auth_method != AuthMethod::ApiKey {
            return Err(AppError::Provider(format!(
                "Custom OpenAI provider '{}' requires API-key authentication for the default model",
                profile.name
            )));
        }
        let provider_config = provider_config_from_profile(
            config,
            credentials,
            credentials_path,
            profile,
            DEFAULT_MAIN_MODEL,
        )
        .await?;
        return Ok(ResolvedRuntimeProvider {
            profile_id: profile.id.clone(),
            provider_kind: Provider::OpenAI,
            provider_config,
        });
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
        if profile.provider_kind != Provider::OpenAI
            || !rushdino_providers::is_official_openai_base_url(profile.base_url.as_deref())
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
    if let Some(mut resolved) = try_resolve_openai(config, credentials, credentials_path).await? {
        set_model(&mut resolved.provider_config, DEFAULT_MAIN_MODEL);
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
    if !accepts_unlisted_models(&profile) && !listed(&catalog) {
        return Err(AppError::Validation(format!(
            "Model '{model}' is unavailable for this provider"
        )));
    }
    resolve_profile_model(config, credentials, credentials_path, profile_id, model).await
}

/// Whether `profile` runs models no catalog lists: a custom endpoint.
fn accepts_unlisted_models(profile: &ProviderProfile) -> bool {
    match profile.provider_kind {
        Provider::OpenAI | Provider::Anthropic => profile.base_url.is_some(),
        Provider::OpenRouter | Provider::OpenCode | Provider::Vercel => false,
    }
}

/// The provider `profile_id` names, running the model Main chat picked for it.
pub async fn resolve_profile_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
) -> Result<ResolvedRuntimeProvider> {
    resolve_profile(config, credentials, credentials_path, profile_id, None).await
}

/// The provider `profile_id` names, running `model` whether or not its catalog lists it.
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
    let key_derived = if profile_id.eq_ignore_ascii_case("openai") {
        try_resolve_openai(config, credentials, credentials_path).await?
    } else if profile_id.eq_ignore_ascii_case("anthropic") {
        try_resolve_anthropic(config, credentials, credentials_path).await?
    } else {
        None
    };
    if let Some(mut resolved) = key_derived {
        if let Some(model) = model {
            set_model(&mut resolved.provider_config, model);
        }
        return Ok(resolved);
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

fn set_model(provider_config: &mut ProviderConfig, model: &str) {
    match provider_config {
        ProviderConfig::OpenAI {
            model: selected, ..
        }
        | ProviderConfig::Anthropic {
            model: selected, ..
        }
        | ProviderConfig::OpenRouter {
            model: selected, ..
        }
        | ProviderConfig::OpenCode {
            model: selected, ..
        }
        | ProviderConfig::Vercel {
            model: selected, ..
        } => *selected = model.to_owned(),
    }
}

fn require_profile<'a>(config: &'a AppConfig, profile_id: &str) -> Result<&'a ProviderProfile> {
    config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| AppError::Provider(format!("provider '{}' does not exist", profile_id)))
}

/// An API key for `kind`'s own endpoint; a profile's key for a custom endpoint never goes there.
fn official_api_key<'a>(
    config: &AppConfig,
    credentials: &'a CredentialsConfig,
    kind: &Provider,
) -> Option<&'a str> {
    let official: Vec<ProviderProfile> = config
        .profiles
        .iter()
        .filter(|profile| profile.base_url.is_none())
        .cloned()
        .collect();
    credentials.secret_for(&official, kind, &AuthMethod::ApiKey)
}

async fn try_resolve_openai(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) = official_api_key(config, credentials, &Provider::OpenAI) {
        let model = if !config.openai.model.trim().is_empty() {
            config.openai.model.clone()
        } else {
            DEFAULT_MAIN_MODEL.to_owned()
        };
        return Ok(Some(ResolvedRuntimeProvider {
            profile_id: "openai".to_owned(),
            provider_kind: Provider::OpenAI,
            provider_config: ProviderConfig::OpenAI {
                auth: OpenAIAuth::ApiKey {
                    api_key: api_key.to_owned(),
                },
                model,
                base_url: None,
            },
        }));
    }

    for profile in &config.profiles {
        if profile.provider_kind == Provider::OpenAI && profile.auth_method == AuthMethod::OAuth {
            if let Ok(access_token) =
                rushdino_auth::valid_access_token(profile, credentials, credentials_path).await
            {
                let Some(model) = config.chat_model_for(&profile.id) else {
                    continue;
                };
                let model = model.to_owned();
                return Ok(Some(ResolvedRuntimeProvider {
                    profile_id: profile.id.clone(),
                    provider_kind: Provider::OpenAI,
                    provider_config: ProviderConfig::OpenAI {
                        auth: OpenAIAuth::Codex { access_token },
                        model,
                        base_url: None,
                    },
                }));
            }
        }
    }

    Ok(None)
}

async fn try_resolve_anthropic(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) = official_api_key(config, credentials, &Provider::Anthropic) {
        let model = if !config.anthropic.model.trim().is_empty() {
            config.anthropic.model.clone()
        } else {
            DEFAULT_ANTHROPIC_MODEL.to_owned()
        };
        return Ok(Some(ResolvedRuntimeProvider {
            profile_id: "anthropic".to_owned(),
            provider_kind: Provider::Anthropic,
            provider_config: ProviderConfig::Anthropic {
                auth: AnthropicAuth::ApiKey {
                    api_key: api_key.to_owned(),
                },
                model,
                base_url: None,
            },
        }));
    }

    for profile in &config.profiles {
        if profile.provider_kind == Provider::Anthropic
            && profile.auth_method == AuthMethod::OAuth
            && rushdino_auth::valid_access_token(profile, credentials, credentials_path)
                .await
                .is_ok()
        {
            let Some(model) = config.chat_model_for(&profile.id) else {
                continue;
            };
            let model = model.to_owned();
            return Ok(Some(ResolvedRuntimeProvider {
                profile_id: profile.id.clone(),
                provider_kind: Provider::Anthropic,
                provider_config: ProviderConfig::Anthropic {
                    auth: AnthropicAuth::OAuthProfile {
                        profile: profile.clone(),
                        credentials_path: credentials_path.to_owned(),
                    },
                    model,
                    base_url: profile.base_url.clone(),
                },
            }));
        }
    }

    Ok(None)
}
