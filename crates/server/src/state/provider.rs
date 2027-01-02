//! Hot-reloadable provider hub: config/credential persistence, per-bot model/effort resolution,
//! and live `/models` discovery backed by a TTL cache.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use reqwest::Client;
use rushdino_agent::{
    provider::{
        AnthropicAuth, OpenAIAuth, Provider, ProviderConfig,
        catalog::{DEFAULT_MAIN_MODEL, ModelRegistry, fetch_models, static_models},
        types::{ModelInfo, ThinkingLevel, TokenProvider},
    },
    react_loop::ModelClient,
};
use rushdino_common::{
    AppConfig, AppError, CredentialsConfig, Result,
    config::{
        AuthMethod, ChatModelChoice, ProfileSecrets, Provider as ProviderKind, ProviderProfile,
    },
};

use crate::constants::MODEL_CACHE_TTL;

#[derive(Debug)]
struct OAuthTokenProvider(crate::auth::CachedTokenSource);

#[async_trait]
impl TokenProvider for OAuthTokenProvider {
    async fn valid_token(&self) -> Result<String> {
        self.0.valid_token().await
    }
}

/// Snapshot of the currently active default provider status.
#[derive(Debug, Clone, Default)]
pub struct ProviderStatus {
    pub chat_ready: bool,
    pub provider_label: Option<String>,
    pub model_name: Option<String>,
    pub profile_id: Option<String>,
    pub runtime_error: Option<String>,
}

/// Resolved LLM client, metadata, and reasoning effort for one bot turn.
pub struct ResolvedTurn {
    pub client: Arc<dyn ModelClient>,
    pub provider_label: Option<String>,
    pub model_name: Option<String>,
    pub profile_id: Option<String>,
    pub context_window: Option<u32>,
    pub thinking_level: ThinkingLevel,
}

#[derive(Clone)]
struct ResolvedModel {
    client: Arc<dyn ModelClient>,
    provider_label: String,
    provider_kind: Option<ProviderKind>,
    model_name: String,
    profile_id: String,
}

struct HubInner {
    config: AppConfig,
    credentials: CredentialsConfig,
    default_model: Option<ResolvedModel>,
    runtime_error: Option<String>,
    cache: HashMap<(String, String), Arc<Provider>>,
}

/// Thread-safe, hot-reloadable manager for provider config, credentials, live model cache,
/// and per-bot provider resolution.
pub struct ProviderHub {
    config_path: PathBuf,
    credentials_path: PathBuf,
    test_override: Option<Arc<dyn ModelClient>>,
    http: Client,
    models: ModelRegistry,
    inner: RwLock<HubInner>,
}

impl ProviderHub {
    pub fn from_disk(
        config_path: PathBuf,
        credentials_path: PathBuf,
        config: AppConfig,
        credentials: CredentialsConfig,
    ) -> Self {
        let (default_model, runtime_error) =
            resolve_default(&config, &credentials, &credentials_path);
        Self {
            config_path,
            credentials_path,
            test_override: None,
            http: Client::new(),
            models: ModelRegistry::new(),
            inner: RwLock::new(HubInner {
                config,
                credentials,
                default_model,
                runtime_error,
                cache: HashMap::new(),
            }),
        }
    }

    pub fn for_test(
        config_path: PathBuf,
        credentials_path: PathBuf,
        config: AppConfig,
        model: Option<Arc<dyn ModelClient>>,
    ) -> Self {
        let default_model = model.clone().map(|client| ResolvedModel {
            client,
            provider_label: "test".to_owned(),
            provider_kind: None,
            model_name: "test-model".to_owned(),
            profile_id: "test-profile".to_owned(),
        });
        let runtime_error = default_model
            .is_none()
            .then(|| "No chat provider configured.".to_owned());
        Self {
            config_path,
            credentials_path,
            test_override: model,
            http: Client::new(),
            models: ModelRegistry::new(),
            inner: RwLock::new(HubInner {
                config,
                credentials: CredentialsConfig::default(),
                default_model,
                runtime_error,
                cache: HashMap::new(),
            }),
        }
    }

    pub fn credentials_path(&self) -> &Path {
        &self.credentials_path
    }

    pub fn config(&self) -> AppConfig {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .clone()
    }

    pub fn credentials(&self) -> CredentialsConfig {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .credentials
            .clone()
    }

    pub fn status(&self) -> ProviderStatus {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        match &guard.default_model {
            Some(resolved) => ProviderStatus {
                chat_ready: true,
                provider_label: Some(resolved.provider_label.clone()),
                model_name: Some(resolved.model_name.clone()),
                profile_id: Some(resolved.profile_id.clone()),
                runtime_error: None,
            },
            None => ProviderStatus {
                chat_ready: false,
                provider_label: None,
                model_name: None,
                profile_id: None,
                runtime_error: guard.runtime_error.clone(),
            },
        }
    }

    pub fn chat_ready(&self) -> bool {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .default_model
            .is_some()
    }

    /// Whether `profile` currently has usable credentials (API key or OAuth access/refresh token).
    pub fn has_credentials(&self, profile: &ProviderProfile) -> bool {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        profile_has_credentials(profile, &guard.credentials)
    }

    /// Resolves the LLM client, model name, and reasoning effort for one bot turn.
    pub fn resolve_for_bot(
        &self,
        bot_profile_id: Option<&str>,
        bot_model: Option<&str>,
        bot_effort: Option<&str>,
    ) -> Result<ResolvedTurn> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let thinking_level =
            resolve_effort(bot_effort, guard.config.agent.thinking_level.as_deref());

        if let Some(mock) = &self.test_override {
            let model_name = bot_model
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| "test-model".to_owned());
            let profile_id = bot_profile_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| "test-profile".to_owned());
            let context_window = self.lookup_context_window(&profile_id, None, &model_name);
            return Ok(ResolvedTurn {
                client: Arc::clone(mock),
                provider_label: Some("test".to_owned()),
                model_name: Some(model_name),
                profile_id: Some(profile_id),
                context_window,
                thinking_level,
            });
        }

        let explicit_profile = bot_profile_id.map(str::trim).filter(|s| !s.is_empty());
        let explicit_model = bot_model.map(str::trim).filter(|s| !s.is_empty());

        if let Some(profile_id) = explicit_profile {
            let profile = guard
                .config
                .profiles
                .iter()
                .find(|p| p.id == profile_id)
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("profile '{profile_id}' not found")))?;
            let model_name = explicit_model
                .map(str::to_owned)
                .unwrap_or_else(|| default_model_for(&profile.provider_kind));
            let key = (profile.id.clone(), model_name.clone());
            let provider = if let Some(cached) = guard.cache.get(&key) {
                Arc::clone(cached)
            } else {
                let built = build_provider(
                    &profile,
                    &model_name,
                    &guard.credentials,
                    &self.credentials_path,
                )?;
                guard.cache.insert(key, Arc::clone(&built));
                built
            };
            let context_window =
                self.lookup_context_window(&profile.id, Some(&profile.provider_kind), &model_name);
            return Ok(ResolvedTurn {
                provider_label: Some(provider.label().to_owned()),
                client: provider as Arc<dyn ModelClient>,
                model_name: Some(model_name),
                profile_id: Some(profile.id),
                context_window,
                thinking_level,
            });
        }

        let Some(default_model) = guard.default_model.clone() else {
            return Err(AppError::Provider(
                guard
                    .runtime_error
                    .clone()
                    .unwrap_or_else(|| "No chat provider configured.".into()),
            ));
        };
        let model_name = explicit_model
            .map(str::to_owned)
            .unwrap_or(default_model.model_name);
        let context_window = self.lookup_context_window(
            &default_model.profile_id,
            default_model.provider_kind.as_ref(),
            &model_name,
        );
        Ok(ResolvedTurn {
            client: default_model.client,
            provider_label: Some(default_model.provider_label),
            model_name: Some(model_name),
            profile_id: Some(default_model.profile_id),
            context_window,
            thinking_level,
        })
    }

    /// Mutates `config.toml`, persists to disk, and hot-reloads the active provider.
    pub fn update_config(&self, f: impl FnOnce(&mut AppConfig) -> Result<()>) -> Result<AppConfig> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.config.clone();
        f(&mut next)?;
        next.save_to_path(&self.config_path)?;
        guard.config = next.clone();
        self.rebuild_locked(&mut guard);
        Ok(next)
    }

    /// Mutates `credentials.toml`, persists owner-only to disk, and hot-reloads the active provider.
    pub fn update_credentials(
        &self,
        f: impl FnOnce(&mut CredentialsConfig) -> Result<()>,
    ) -> Result<CredentialsConfig> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut next = guard.credentials.clone();
        f(&mut next)?;
        next.save_to_path(&self.credentials_path)?;
        guard.credentials = next.clone();
        self.rebuild_locked(&mut guard);
        Ok(next)
    }

    /// Creates or updates a provider profile (plus optional API key / default model), saves disk
    /// files, invalidates that profile's model cache, and hot-reloads.
    pub fn upsert_profile(
        &self,
        profile: ProviderProfile,
        api_key: Option<Option<String>>,
        default_model: Option<String>,
    ) -> Result<ProviderProfile> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut next_cfg = guard.config.clone();
        let mut next_creds = guard.credentials.clone();

        if let Some(existing) = next_cfg.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile.clone();
        } else {
            next_cfg.profiles.push(profile.clone());
        }

        if let Some(key_patch) = api_key {
            let entry = next_creds.profiles.entry(profile.id.clone()).or_default();
            entry.api_key = key_patch
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
        }

        let clean_model = default_model
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty());
        if let Some(model) = clean_model {
            next_cfg.chat_model_choice = Some(ChatModelChoice {
                profile_id: profile.id.clone(),
                model,
            });
        } else if next_cfg.chat_model_choice.is_none()
            && profile_has_credentials(&profile, &next_creds)
        {
            next_cfg.chat_model_choice = Some(ChatModelChoice {
                profile_id: profile.id.clone(),
                model: default_model_for(&profile.provider_kind),
            });
        }

        next_cfg.save_to_path(&self.config_path)?;
        next_creds.save_to_path(&self.credentials_path)?;
        guard.config = next_cfg;
        guard.credentials = next_creds;
        self.models.remove(&profile.id);
        self.rebuild_locked(&mut guard);
        Ok(profile)
    }

    /// Removes a provider profile, deletes its saved credentials, and hot-reloads.
    pub fn delete_profile(&self, id: &str) -> Result<()> {
        let id = id.trim();
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut next_cfg = guard.config.clone();
        let before = next_cfg.profiles.len();
        next_cfg.profiles.retain(|p| p.id != id);
        if next_cfg.profiles.len() == before {
            return Err(AppError::NotFound(format!("profile '{id}' not found")));
        }
        if next_cfg
            .chat_model_choice
            .as_ref()
            .is_some_and(|c| c.profile_id == id)
        {
            next_cfg.chat_model_choice = None;
        }
        if next_cfg
            .dream_model_choice
            .as_ref()
            .is_some_and(|c| c.profile_id == id)
        {
            next_cfg.dream_model_choice = None;
        }
        let mut next_creds = guard.credentials.clone();
        next_creds.profiles.remove(id);

        next_cfg.save_to_path(&self.config_path)?;
        next_creds.save_to_path(&self.credentials_path)?;
        guard.config = next_cfg;
        guard.credentials = next_creds;
        self.models.remove(id);
        self.rebuild_locked(&mut guard);
        Ok(())
    }

    /// Reloads `credentials.toml` from disk (after OAuth token write) and sets `chat_model_choice`
    /// to `connected_profile_id` when no default choice is configured yet.
    pub fn reload_after_oauth(&self, connected_profile_id: &str) -> Result<()> {
        let fresh_creds =
            CredentialsConfig::load_from_path(&self.credentials_path)?.with_env_fallbacks();
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.credentials = fresh_creds;

        if guard.config.chat_model_choice.is_none()
            && let Some(profile) = guard
                .config
                .profiles
                .iter()
                .find(|p| p.id == connected_profile_id)
                .cloned()
        {
            guard.config.chat_model_choice = Some(ChatModelChoice {
                profile_id: profile.id.clone(),
                model: default_model_for(&profile.provider_kind),
            });
            let _ = guard.config.save_to_path(&self.config_path);
        }
        self.models.remove(connected_profile_id);
        self.rebuild_locked(&mut guard);
        Ok(())
    }

    /// Returns models for `profile_id` using the in-memory TTL cache, fetching live from the
    /// provider API on miss or when `refresh` is true, and falling back to static models on error.
    pub async fn list_models(&self, profile_id: &str, refresh: bool) -> Result<Vec<ModelInfo>> {
        if !refresh && let Some(cached) = self.models.get_fresh(profile_id, MODEL_CACHE_TTL) {
            return Ok(cached);
        }

        let (profile, secrets) = {
            let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
            let profile = guard
                .config
                .profiles
                .iter()
                .find(|p| p.id == profile_id)
                .cloned()
                .ok_or_else(|| AppError::NotFound(format!("profile '{profile_id}' not found")))?;
            let secrets = guard.credentials.profiles.get(profile_id).cloned();
            (profile, secrets)
        };

        let api_key = secrets
            .as_ref()
            .and_then(|s| s.api_key.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let oauth_token = if profile.auth_method == AuthMethod::OAuth {
            let source =
                crate::auth::CachedTokenSource::new(profile.clone(), self.credentials_path.clone());
            source.valid_token().await.ok()
        } else {
            None
        };

        let live = fetch_models(
            &self.http,
            &profile.provider_kind,
            profile.base_url.as_deref(),
            api_key.as_deref(),
            oauth_token.as_deref(),
        )
        .await;

        let models = match live {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => static_models(profile.provider_kind.clone()),
            Err(err) => {
                tracing::debug!(
                    profile_id = %profile.id,
                    error = %err,
                    "live model catalog fetch failed; using static fallback"
                );
                static_models(profile.provider_kind.clone())
            }
        };

        if !models.is_empty() {
            self.models.set(profile.id, models.clone());
        }
        Ok(models)
    }

    fn lookup_context_window(
        &self,
        profile_id: &str,
        provider_kind: Option<&ProviderKind>,
        model_name: &str,
    ) -> Option<u32> {
        if let Some(window) = self
            .models
            .find(profile_id, model_name)
            .and_then(|m| m.context_window)
        {
            return Some(window);
        }
        provider_kind
            .into_iter()
            .flat_map(|kind| static_models(kind.clone()))
            .find(|m| m.id == model_name)
            .and_then(|m| m.context_window)
    }

    fn rebuild_locked(&self, guard: &mut HubInner) {
        guard.cache.clear();
        if let Some(mock) = &self.test_override {
            guard.default_model = Some(ResolvedModel {
                client: Arc::clone(mock),
                provider_label: "test".to_owned(),
                provider_kind: None,
                model_name: "test-model".to_owned(),
                profile_id: "test-profile".to_owned(),
            });
            guard.runtime_error = None;
            return;
        }
        let (default_model, runtime_error) =
            resolve_default(&guard.config, &guard.credentials, &self.credentials_path);
        guard.default_model = default_model;
        guard.runtime_error = runtime_error;
    }
}

/// Returns the default static model ID for `kind`, falling back to `DEFAULT_MAIN_MODEL`.
pub fn default_model_for(kind: &ProviderKind) -> String {
    static_models(kind.clone())
        .into_iter()
        .next()
        .map(|m| m.id)
        .unwrap_or_else(|| DEFAULT_MAIN_MODEL.to_owned())
}

fn resolve_effort(bot_effort: Option<&str>, config_effort: Option<&str>) -> ThinkingLevel {
    bot_effort
        .and_then(|s| s.parse::<ThinkingLevel>().ok())
        .or_else(|| config_effort.and_then(|s| s.parse::<ThinkingLevel>().ok()))
        .unwrap_or(ThinkingLevel::Medium)
}

fn profile_has_credentials(profile: &ProviderProfile, credentials: &CredentialsConfig) -> bool {
    let Some(secrets) = credentials.profiles.get(&profile.id) else {
        return false;
    };
    has_non_empty(secrets.api_key.as_deref())
        || has_non_empty(secrets.access_token.as_deref())
        || has_non_empty(secrets.refresh_token.as_deref())
}

fn has_non_empty(raw: Option<&str>) -> bool {
    raw.map(str::trim).is_some_and(|s| !s.is_empty())
}

fn resolve_default(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
) -> (Option<ResolvedModel>, Option<String>) {
    match connect_default(config, credentials, credentials_path) {
        Ok((provider, profile_id, provider_kind)) => {
            let provider_label = provider.label().to_owned();
            let model_name = provider.model().to_owned();
            (
                Some(ResolvedModel {
                    client: provider as Arc<dyn ModelClient>,
                    provider_label,
                    provider_kind: Some(provider_kind),
                    model_name,
                    profile_id,
                }),
                None,
            )
        }
        Err(err) => (None, Some(err.to_string())),
    }
}

fn connect_default(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
) -> Result<(Arc<Provider>, String, ProviderKind)> {
    if let Some(choice) = &config.chat_model_choice
        && let Some(profile) = config.profiles.iter().find(|p| p.id == choice.profile_id)
    {
        let provider = build_provider(profile, &choice.model, credentials, credentials_path)?;
        return Ok((provider, profile.id.clone(), profile.provider_kind.clone()));
    }
    for profile in &config.profiles {
        let model = default_model_for(&profile.provider_kind);
        if let Ok(provider) = build_provider(profile, &model, credentials, credentials_path) {
            return Ok((provider, profile.id.clone(), profile.provider_kind.clone()));
        }
    }
    Err(AppError::Provider(
        "No usable provider configured in ~/.rushdino/config.toml.".into(),
    ))
}

fn build_provider(
    profile: &ProviderProfile,
    model: &str,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
) -> Result<Arc<Provider>> {
    let model = model.trim().to_owned();
    let api_key = || {
        credentials
            .profiles
            .get(&profile.id)
            .and_then(|s| s.api_key.as_deref())
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| AppError::Provider(format!("missing API key for '{}'", profile.id)))
    };
    let ensure_oauth = || -> Result<Arc<OAuthTokenProvider>> {
        let has_tokens = credentials
            .profiles
            .get(&profile.id)
            .is_some_and(|s: &ProfileSecrets| {
                has_non_empty(s.access_token.as_deref())
                    || has_non_empty(s.refresh_token.as_deref())
            });
        if !has_tokens {
            return Err(AppError::Provider(format!(
                "OAuth sign-in required for '{}'",
                profile.id
            )));
        }
        Ok(Arc::new(OAuthTokenProvider(
            crate::auth::CachedTokenSource::new(profile.clone(), credentials_path.to_owned()),
        )))
    };

    let cfg = match profile.provider_kind {
        ProviderKind::OpenRouter => ProviderConfig::OpenRouter {
            model,
            api_key: api_key()?,
            base_url: profile.base_url.clone(),
        },
        ProviderKind::Vercel => ProviderConfig::Vercel {
            model,
            api_key: api_key()?,
            base_url: profile.base_url.clone(),
        },
        ProviderKind::OpenAI => ProviderConfig::OpenAI {
            auth: OpenAIAuth::CodexProfile {
                token_provider: ensure_oauth()?,
            },
            model,
            base_url: profile.base_url.clone(),
        },
        ProviderKind::Anthropic => ProviderConfig::Anthropic {
            auth: if profile.auth_method == AuthMethod::ApiKey {
                AnthropicAuth::ApiKey {
                    api_key: api_key()?,
                }
            } else {
                AnthropicAuth::OAuthProfile {
                    token_provider: ensure_oauth()?,
                }
            },
            model,
            base_url: profile.base_url.clone(),
        },
        ProviderKind::OpenCode | ProviderKind::Antigravity => {
            return Err(AppError::Provider(format!(
                "{} is not enabled in direct-HTTP mode",
                profile.provider_kind.display_name()
            )));
        }
    };
    Ok(Arc::new(Provider::from_config(&cfg)?))
}
