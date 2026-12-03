use std::{path::Path, sync::Arc};

use rushdino_common::{
    config::{ProfileSecrets, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::{AnthropicAuth, OpenAIAuth, ProviderConfig, TokenProvider};

#[derive(Debug)]
struct ProfileTokenProvider(rushdino_auth::CachedTokenSource);

#[async_trait::async_trait]
impl TokenProvider for ProfileTokenProvider {
    async fn valid_token(&self) -> Result<String> {
        self.0.valid_token().await
    }
}

fn token_provider(profile: &ProviderProfile, credentials_path: &Path) -> Arc<dyn TokenProvider> {
    Arc::new(ProfileTokenProvider(rushdino_auth::CachedTokenSource::new(
        profile.clone(),
        credentials_path.to_owned(),
    )))
}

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
        Provider::OpenRouter => Ok(ProviderConfig::OpenRouter {
            api_key: gateway_api_key(profile, credentials)?,
            model: model.clone(),
            base_url: Some(crate::openrouter_catalog::base_url(profile)?),
        }),
        Provider::OpenCode => Ok(ProviderConfig::OpenCode {
            api_key: gateway_api_key(profile, credentials)?,
            model: model.clone(),
            base_url: profile.base_url.clone(),
            routes: crate::opencode_catalog::cached_routes(&config.data_dir, profile),
        }),
        Provider::Vercel => Ok(ProviderConfig::Vercel {
            api_key: gateway_api_key(profile, credentials)?,
            model: model.clone(),
            base_url: Some(crate::vercel_catalog::base_url(profile)?),
        }),
        Provider::Antigravity => Err(AppError::Provider(format!(
            "Antigravity profile '{}' must resolve through the local `agy` CLI",
            profile.id
        ))),
        // `require_usable` has passed, so these are subscription sign-in profiles.
        Provider::OpenAI => {
            rushdino_auth::valid_access_token(profile, credentials, credentials_path).await?;
            Ok(ProviderConfig::OpenAI {
                auth: OpenAIAuth::CodexProfile {
                    token_provider: token_provider(profile, credentials_path),
                },
                model: model.clone(),
                // The official endpoint, or a test build's loopback mock.
                base_url: profile.sign_in_endpoint().map_err(AppError::Provider)?,
            })
        }
        Provider::Anthropic => {
            rushdino_auth::valid_access_token(profile, credentials, credentials_path).await?;
            Ok(ProviderConfig::Anthropic {
                auth: AnthropicAuth::OAuthProfile {
                    token_provider: token_provider(profile, credentials_path),
                },
                model: model.clone(),
                base_url: profile.sign_in_endpoint().map_err(AppError::Provider)?,
            })
        }
    }
}

fn gateway_api_key(profile: &ProviderProfile, credentials: &CredentialsConfig) -> Result<String> {
    crate::provider_profiles::require_gateway_api_key_auth(
        &profile.provider_kind,
        &profile.auth_method,
    )?;
    require_api_key(credentials.profiles.get(&profile.id), &profile.id)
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
        Provider::Antigravity => "antigravity",
        Provider::OpenRouter => "openrouter",
        Provider::OpenCode => "opencode",
        Provider::Vercel => "vercel",
    }
}
