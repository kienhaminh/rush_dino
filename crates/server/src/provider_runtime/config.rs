use std::path::Path;

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::{AnthropicAuth, OpenAIAuth, ProviderConfig};

pub(crate) async fn provider_config_from_profile(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile: &ProviderProfile,
    model: &str,
) -> Result<ProviderConfig> {
    let model = model.trim();
    if model.is_empty() {
        return Err(AppError::Provider(format!(
            "Set a model for {} with `rushdino configure --model` first",
            profile.name
        )));
    }
    let model = model.to_owned();
    // A saved OpenAI or Anthropic API-key profile still loads but never runs.
    profile.require_usable()?;

    match profile.provider_kind {
        Provider::OpenRouter => {
            if profile.auth_method != AuthMethod::ApiKey {
                return Err(AppError::Validation(
                    "OpenRouter requires API-key authentication".into(),
                ));
            }
            Ok(ProviderConfig::OpenRouter {
                api_key: require_api_key(credentials.profiles.get(&profile.id), &profile.id)?,
                model: model.clone(),
                base_url: Some(crate::openrouter_catalog::base_url(profile)?),
            })
        }
        Provider::OpenCode => {
            if profile.auth_method != AuthMethod::ApiKey {
                return Err(AppError::Validation(
                    "OpenCode requires API-key authentication".into(),
                ));
            }
            Ok(ProviderConfig::OpenCode {
                api_key: require_api_key(credentials.profiles.get(&profile.id), &profile.id)?,
                model: model.clone(),
                base_url: profile.base_url.clone(),
                routes: crate::opencode_catalog::cached_routes(&config.data_dir, profile),
            })
        }
        Provider::Vercel => {
            if profile.auth_method != AuthMethod::ApiKey {
                return Err(AppError::Validation(
                    "Vercel AI Gateway requires API-key authentication".into(),
                ));
            }
            Ok(ProviderConfig::Vercel {
                api_key: require_api_key(credentials.profiles.get(&profile.id), &profile.id)?,
                model: model.clone(),
                base_url: Some(crate::vercel_catalog::base_url(profile)?),
            })
        }
        // `require_usable` has passed, so these are subscription sign-in profiles.
        Provider::OpenAI => {
            let access_token =
                rushdino_auth::valid_access_token(profile, credentials, credentials_path).await?;
            Ok(ProviderConfig::OpenAI {
                auth: OpenAIAuth::Codex { access_token },
                model: model.clone(),
                // The official endpoint, or a test build's loopback mock.
                base_url: profile.sign_in_endpoint().map_err(AppError::Provider)?,
            })
        }
        Provider::Anthropic => {
            rushdino_auth::valid_access_token(profile, credentials, credentials_path).await?;
            Ok(ProviderConfig::Anthropic {
                auth: AnthropicAuth::OAuthProfile {
                    profile: profile.clone(),
                    credentials_path: credentials_path.to_owned(),
                },
                model: model.clone(),
                base_url: profile.sign_in_endpoint().map_err(AppError::Provider)?,
            })
        }
    }
}

fn require_api_key(secrets: Option<&ProfileSecrets>, profile_id: &str) -> Result<String> {
    let api_key = secrets
        .and_then(|secret| secret.api_key.as_deref())
        .map(str::trim)
        .unwrap_or("");
    if api_key.is_empty() {
        return Err(AppError::Provider(format!(
            "provider '{}' requires an API key",
            profile_id
        )));
    }
    Ok(api_key.to_owned())
}

pub fn provider_kind_label(kind: &Provider) -> &'static str {
    match kind {
        Provider::OpenAI => "openai",
        Provider::Anthropic => "anthropic",
        Provider::OpenRouter => "openrouter",
        Provider::OpenCode => "opencode",
        Provider::Vercel => "vercel",
    }
}
