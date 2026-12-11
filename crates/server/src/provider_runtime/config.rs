use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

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

type TokenSourceKey = (String, PathBuf);
type TokenSourceEntry = (ProviderProfile, Arc<ProfileTokenProvider>);

/// Process-wide cache of `CachedTokenSource` per `(profile_id, credentials_path)` so turns
/// reuse warm OAuth token caches instead of constructing cold sources and taking OS `flock`s.
#[derive(Debug, Default)]
pub(crate) struct TokenSourceCache {
    sources: RwLock<HashMap<TokenSourceKey, TokenSourceEntry>>,
    pub(super) model_lists: super::subscription_models::SubscriptionModelsCache,
}

impl TokenSourceCache {
    pub(crate) fn get_or_insert(
        &self,
        profile: &ProviderProfile,
        credentials_path: &Path,
    ) -> Arc<dyn TokenProvider> {
        let key = (profile.id.clone(), credentials_path.to_path_buf());
        {
            let guard = self.sources.read().unwrap_or_else(|e| e.into_inner());
            if let Some((cached_profile, provider)) = guard.get(&key) {
                if cached_profile == profile {
                    return provider.clone();
                }
            }
        }
        let mut guard = self.sources.write().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_profile, provider)) = guard.get(&key) {
            if cached_profile == profile {
                return provider.clone();
            }
        }
        let provider = Arc::new(ProfileTokenProvider(rushdino_auth::CachedTokenSource::new(
            profile.clone(),
            credentials_path.to_owned(),
        )));
        guard.insert(key, (profile.clone(), provider.clone()));
        provider
    }
}

fn token_provider(
    profile: &ProviderProfile,
    credentials_path: &Path,
    token_sources: Option<&TokenSourceCache>,
) -> Arc<dyn TokenProvider> {
    match token_sources {
        Some(cache) => cache.get_or_insert(profile, credentials_path),
        None => Arc::new(ProfileTokenProvider(rushdino_auth::CachedTokenSource::new(
            profile.clone(),
            credentials_path.to_owned(),
        ))),
    }
}

pub(crate) async fn provider_config_from_profile_with_cache(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    token_sources: Option<&TokenSourceCache>,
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
            let token_provider = token_provider(profile, credentials_path, token_sources);
            token_provider.valid_token().await?;
            Ok(ProviderConfig::OpenAI {
                auth: OpenAIAuth::CodexProfile { token_provider },
                model: model.clone(),
                // The official endpoint, or a test build's loopback mock.
                base_url: profile.sign_in_endpoint().map_err(AppError::Provider)?,
            })
        }
        Provider::Anthropic => {
            let token_provider = token_provider(profile, credentials_path, token_sources);
            token_provider.valid_token().await?;
            Ok(ProviderConfig::Anthropic {
                auth: AnthropicAuth::OAuthProfile { token_provider },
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

#[cfg(test)]
mod tests {
    use rushdino_common::config::AuthMethod;

    use super::*;

    #[test]
    fn token_source_cache_reuses_entry_until_profile_changes() {
        let cache = TokenSourceCache::default();
        let path = PathBuf::from("/tmp/nonexistent-creds.toml");
        let mut profile = ProviderProfile {
            id: "openai".to_owned(),
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        };
        let a = cache.get_or_insert(&profile, &path);
        let b = cache.get_or_insert(&profile, &path);
        assert!(Arc::ptr_eq(&a, &b));

        profile.base_url = Some("https://example.test/v1".to_owned());
        let c = cache.get_or_insert(&profile, &path);
        assert!(!Arc::ptr_eq(&a, &c));
    }
}
