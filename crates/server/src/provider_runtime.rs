use std::{
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use rushdino_agent::{
    engine_deps::EngineBuildInput, AgentConfig, AgentEngine, KnowledgeGraphAccess,
};
use rushdino_auth::{refresh_access_token, refresh_anthropic_token};
use rushdino_common::jev::JevClient;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    service_usage::ServiceUsageStore,
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_knowledge_graph::KnowledgeGraphService;
use rushdino_providers::{
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
    ProviderService,
};

use crate::{
    knowledge_graph_bridge::KnowledgeGraphBridge,
    mcp_manager::McpManager,
    runtime_state::{RuntimeState, RuntimeStatus},
};

/// Held while an OAuth token is refreshed and the credentials are rewritten, for every provider.
pub(crate) static OAUTH_REFRESH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What storing a refreshed token pair did.
#[derive(Debug, PartialEq, Eq)]
enum Stored {
    /// The pair is now stored for the profile.
    Refreshed,
    /// The stored refresh token had changed while this refresh ran, so another refresh won and
    /// its access token is used instead.
    Adopted(String),
}

/// Stores `tokens`, got by spending `used_refresh_token`, for `profile_id` in `credentials`.
fn store_refreshed_tokens(
    credentials: &mut CredentialsConfig,
    profile_id: &str,
    used_refresh_token: &str,
    tokens: &rushdino_auth::OAuthTokens,
) -> Result<Stored> {
    let changed = || AppError::Provider("OAuth credentials changed during refresh".into());
    let entry = credentials
        .profiles
        .get_mut(profile_id)
        .ok_or_else(changed)?;
    if entry.refresh_token.as_deref() != Some(used_refresh_token) {
        return entry
            .access_token
            .clone()
            .map(Stored::Adopted)
            .ok_or_else(changed);
    }
    entry.access_token = Some(tokens.access_token.clone());
    entry.refresh_token = Some(tokens.refresh_token.clone());
    entry.token_expires_at = Some(tokens.expires_at);
    Ok(Stored::Refreshed)
}

#[derive(Debug)]
pub struct ResolvedRuntimeProvider {
    pub profile_id: String,
    pub provider_kind: Provider,
    pub provider_config: ProviderConfig,
}

pub fn runtime_status_from_config(
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> RuntimeStatus {
    let effective_profile_id = config.default_profile_id.clone().or_else(|| {
        if credentials.effective_openai_key().is_some()
            || credentials.effective_openai_oauth().is_some()
        {
            Some("openai".to_owned())
        } else if credentials.effective_anthropic_key().is_some()
            || credentials.effective_anthropic_oauth().is_some()
        {
            Some("anthropic".to_owned())
        } else {
            config
                .profiles
                .iter()
                .find(|p| p.provider_kind == Provider::Ollama)
                .map(|p| p.id.clone())
        }
    });

    let effective_provider_kind = effective_profile_id.as_ref().and_then(|profile_id| {
        config
            .profiles
            .iter()
            .find(|profile| profile.id == *profile_id)
            .map(|profile| profile.provider_kind.clone())
            .or_else(|| match profile_id.to_lowercase().as_str() {
                "openai" | "openai-oauth" => Some(Provider::OpenAI),
                "anthropic" | "anthropic-oauth" => Some(Provider::Anthropic),
                "ollama" => Some(Provider::Ollama),
                _ => None,
            })
    });

    RuntimeStatus {
        effective_profile_id,
        effective_provider_kind,
        unavailable_error: None,
    }
}

pub fn collect_trace_secrets(credentials: &CredentialsConfig) -> Vec<String> {
    let mut secrets = Vec::new();
    for key in [
        credentials.openai_api_key.as_ref(),
        credentials.anthropic_api_key.as_ref(),
        credentials.brave_api_key.as_ref(),
        credentials.typesafe_api_key.as_ref(),
        credentials.gemini_api_key.as_ref(),
        credentials.api_secret.as_ref(),
        credentials.telegram_bot_token.as_ref(),
    ] {
        if let Some(value) = key.map(|s| s.trim()).filter(|v| !v.is_empty()) {
            secrets.push(value.to_owned());
        }
    }
    for profile in credentials.profiles.values() {
        for value in [
            profile.api_key.as_ref(),
            profile.access_token.as_ref(),
            profile.refresh_token.as_ref(),
        ] {
            if let Some(value) = value.map(|s| s.trim()).filter(|v| !v.is_empty()) {
                secrets.push(value.to_owned());
            }
        }
    }
    secrets
}

pub fn validate_default_profile_execution(
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<(String, Provider)> {
    if let Some(profile_id) = config
        .default_profile_id
        .as_ref()
        .filter(|id| !id.trim().is_empty())
    {
        if profile_id.eq_ignore_ascii_case("openai") {
            if credentials.effective_openai_key().is_some()
                || credentials.effective_openai_oauth().is_some()
            {
                return Ok(("openai".to_owned(), Provider::OpenAI));
            }
        } else if profile_id.eq_ignore_ascii_case("anthropic") {
            if credentials.effective_anthropic_key().is_some()
                || credentials.effective_anthropic_oauth().is_some()
            {
                return Ok(("anthropic".to_owned(), Provider::Anthropic));
            }
        } else if profile_id.eq_ignore_ascii_case("ollama") {
            return Ok(("ollama".to_owned(), Provider::Ollama));
        }

        let profile = require_profile(config, profile_id)?;
        let secrets = credentials.profiles.get(&profile.id);

        if profile.default_model.trim().is_empty() {
            return Err(AppError::Provider(format!(
                "default profile '{}' has an empty default model",
                profile.id
            )));
        }

        match profile.provider_kind {
            Provider::Ollama => return Ok((profile.id.clone(), profile.provider_kind.clone())),
            Provider::OpenRouter => {
                if profile.auth_method != AuthMethod::ApiKey {
                    return Err(AppError::Validation(
                        "OpenRouter requires API-key authentication".into(),
                    ));
                }
                require_api_key(credentials.profiles.get(&profile.id), &profile.id)?;
                crate::openrouter_catalog::base_url(profile)?;
                return Ok((profile.id.clone(), profile.provider_kind.clone()));
            }
            Provider::OpenAI | Provider::Anthropic => {
                if profile.auth_method == AuthMethod::OAuth {
                    if !has_openai_oauth_runtime_credentials(secrets) {
                        return Err(AppError::Provider(format!(
                            "default profile '{}' requires OAuth login — no access token found",
                            profile.id
                        )));
                    }
                } else {
                    let api_key = secrets
                        .and_then(|secret| secret.api_key.as_deref())
                        .map(str::trim)
                        .unwrap_or("");
                    if api_key.is_empty() {
                        return Err(AppError::Provider(format!(
                            "default profile '{}' requires an API key",
                            profile.id
                        )));
                    }
                }
                return Ok((profile.id.clone(), profile.provider_kind.clone()));
            }
        }
    }

    if credentials.effective_openai_key().is_some()
        || credentials.effective_openai_oauth().is_some()
    {
        return Ok(("openai".to_owned(), Provider::OpenAI));
    }
    if credentials.effective_anthropic_key().is_some()
        || credentials.effective_anthropic_oauth().is_some()
    {
        return Ok(("anthropic".to_owned(), Provider::Anthropic));
    }
    if let Some(p) = config
        .profiles
        .iter()
        .find(|p| p.provider_kind == Provider::Ollama)
    {
        return Ok((p.id.clone(), Provider::Ollama));
    }

    Err(AppError::Provider(
        "default_profile_id is not set; execution requires a configured default profile or active credentials".to_owned(),
    ))
}

/// Reload configuration and rebuild the agent engine.
pub async fn refresh_runtime_from_disk(
    runtime: &RuntimeState,
    mcp_manager: Option<&McpManager>,
) -> Result<()> {
    let _refresh = runtime.refresh_lock.lock().await;
    let config = Arc::new(AppConfig::load_from_path(runtime.config_path())?);
    let mut credentials =
        CredentialsConfig::load_from_path(runtime.credentials_path())?.with_env_fallbacks();
    let mut status = runtime_status_from_config(config.as_ref(), &credentials);
    let resolve_res = resolve_default_profile_provider(
        config.as_ref(),
        &mut credentials,
        runtime.credentials_path(),
    )
    .await;

    match resolve_res {
        Ok(resolved) => {
            let pool = runtime.pool();
            let service_usage = Arc::new(ServiceUsageStore::new(pool.clone()));
            let provider = Arc::new(ProviderService::from_config(&resolved.provider_config)?);

            let jev = credentials
                .typesafe_api_key
                .clone()
                .filter(|key| !key.trim().is_empty())
                .or_else(|| {
                    std::env::var("TYPESAFE_API_KEY")
                        .ok()
                        .filter(|key| !key.trim().is_empty())
                })
                .map(|key| {
                    JevClient::new(key)
                        .map(|client| Arc::new(client.with_usage_store(service_usage.clone())))
                })
                .transpose()?;
            let background_spans: Arc<std::sync::OnceLock<rushdino_agent::tracing::SpanOpener>> =
                Arc::default();
            let knowledge_graph_service = config.knowledge_graph.enabled.then(|| {
                let spend = runtime.spend();
                let spans = background_spans.clone();
                let service = KnowledgeGraphService::new(
                    (*pool).clone(),
                    provider.clone(),
                    config.knowledge_graph.clone(),
                )
                .with_chat_hook(Arc::new(move |provider, request| {
                    let scope = rushdino_agent::spend::SpendScope::new(
                        spend.clone(),
                        rushdino_agent::spend::Origin::Background,
                        Some("knowledge_graph".to_owned()),
                    );
                    let spans = spans.clone();
                    Box::pin(async move {
                        rushdino_agent::spend::scoped(
                            scope,
                            rushdino_agent::tracing::traced::chat(
                                &provider,
                                request,
                                rushdino_agent::tracing::Purpose::KgExtraction,
                                spans.get(),
                            ),
                        )
                        .await
                    })
                }));
                Arc::new(if let Some(jev) = &jev {
                    service.with_jev(jev.clone())
                } else {
                    service
                })
            });
            let knowledge_graph_bridge = knowledge_graph_service.as_ref().map(|gw| {
                Arc::new(KnowledgeGraphBridge::new(gw.clone())) as Arc<dyn KnowledgeGraphAccess>
            });

            let auth_method = match &resolved.provider_config {
                ProviderConfig::OpenRouter { .. } => AuthMethod::ApiKey,
                ProviderConfig::OpenAI { auth, .. } => match auth {
                    OpenAIAuth::ApiKey { .. } => AuthMethod::ApiKey,
                    OpenAIAuth::Codex { .. } => AuthMethod::OAuth,
                },
                ProviderConfig::Ollama { api_key, .. } => {
                    if api_key.as_deref().unwrap_or_default().trim().is_empty() {
                        AuthMethod::None
                    } else {
                        AuthMethod::ApiKey
                    }
                }
                ProviderConfig::Anthropic { auth, .. } => match auth {
                    AnthropicAuth::ApiKey { .. } => AuthMethod::ApiKey,
                    AnthropicAuth::OAuth { .. } => AuthMethod::OAuth,
                },
            };
            let agent_config = {
                use rushdino_agent::memory_bootstrap::{
                    DEFAULT_BOOTSTRAP_MAX_CHARS, DEFAULT_BOOTSTRAP_TOTAL_MAX_CHARS,
                };
                AgentConfig {
                    tool_selection: config.agent.tool_selection,
                    model_selection: config.agent.model_selection,
                    tool_evaluation: config.agent.tool_evaluation,
                    thinking_level: config
                        .agent
                        .thinking_level
                        .as_deref()
                        .and_then(rushdino_providers::types::ThinkingLevel::parse)
                        .unwrap_or(rushdino_providers::types::ThinkingLevel::Medium),
                    bootstrap_max_chars: config
                        .bootstrap
                        .max_chars_per_file
                        .unwrap_or(DEFAULT_BOOTSTRAP_MAX_CHARS),
                    bootstrap_total_max_chars: config
                        .bootstrap
                        .max_total_chars
                        .unwrap_or(DEFAULT_BOOTSTRAP_TOTAL_MAX_CHARS),
                    max_context_tokens: config.agent.max_context_tokens.unwrap_or(200_000),
                    max_iterations: config
                        .agent
                        .max_iterations
                        .unwrap_or(AgentConfig::default().max_iterations),
                    repeated_tool_calls: config.limits.repeated_tool_calls,
                    compaction: config.compaction.clone(),
                    ..AgentConfig::default()
                }
            };
            let mut engine_inner = AgentEngine::new(
                EngineBuildInput {
                    provider,
                    pool,
                    home_dir: config.data_dir.clone(),
                    brave_api_key: credentials.brave_api_key.clone(),
                    brave_search_endpoint: config.brave_search_endpoint.clone(),
                    allowed_external_hosts: config.security.allowed_external_hosts.clone(),
                    gemini_api_key: credentials.gemini_api_key.clone(),
                    config: agent_config,
                    runtime: runtime.agent_runtime(),
                    system_broker: runtime.system_broker(),
                    knowledge_graph: knowledge_graph_bridge,
                    jev,
                    broadcast_tx: runtime.broadcast_tx(),
                    tracing_config: config.tracing.clone(),
                    trace_secrets: collect_trace_secrets(&credentials),
                    spend: runtime.spend(),
                    safety: runtime.safety(),
                    prompt_config: config.prompt.clone(),
                    capabilities: config.capabilities.clone(),
                },
                provider_kind_label(&resolved.provider_kind).to_owned(),
                auth_method,
            )?;
            engine_inner.set_thinking_level_override_arc(runtime.thinking_level_override.clone());
            // Re-register MCP tools into the fresh engine's tool registry.
            if let Some(mgr) = mcp_manager {
                mgr.register_into(&engine_inner.tool_registry);
            }
            let engine = Arc::new(engine_inner);
            if let Some(previous) = runtime.engine_opt() {
                previous.stop_background_work().await;
            }
            engine.start_background_work();
            let _ = background_spans.set(rushdino_agent::tracing::SpanOpener::new(
                engine.trace_store().clone(),
                engine.trace_identity(),
            ));

            runtime.set_graph_profile(Some((
                resolved.profile_id.clone(),
                engine.plan_model().to_owned(),
            )));

            status.effective_profile_id = Some(resolved.profile_id);
            status.effective_provider_kind = Some(resolved.provider_kind);
            status.unavailable_error = None;
            runtime.update_available(config, engine, knowledge_graph_service, status);
        }
        Err(err) => {
            if let Some(previous) = runtime.engine_opt() {
                previous.stop_background_work().await;
            }
            runtime.set_graph_profile(None);
            status.unavailable_error = Some(err.to_string());
            tracing::warn!("runtime refresh unavailable: {err}");
            runtime.update_unavailable(config, status);
        }
    }

    Ok(())
}

pub async fn resolve_default_profile_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<ResolvedRuntimeProvider> {
    if let Some(profile_id) = config
        .default_profile_id
        .as_ref()
        .filter(|id| !id.trim().is_empty())
    {
        return resolve_profile_provider(config, credentials, credentials_path, profile_id).await;
    }

    // Auto-selection priority: OpenAI -> Anthropic -> Ollama
    if let Some(p) = try_resolve_openai(config, credentials, credentials_path).await? {
        return Ok(p);
    }

    if let Some(p) = try_resolve_anthropic(config, credentials, credentials_path).await? {
        return Ok(p);
    }

    if let Some(profile) = config
        .profiles
        .iter()
        .find(|p| p.provider_kind == Provider::Ollama)
    {
        return resolve_profile_provider(config, credentials, credentials_path, &profile.id).await;
    }

    Err(AppError::Provider(
        "default_profile_id is not set; execution requires a configured default profile or active credentials".to_owned(),
    ))
}

pub async fn resolve_profile_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
) -> Result<ResolvedRuntimeProvider> {
    if profile_id.eq_ignore_ascii_case("openai") {
        if let Some(p) = try_resolve_openai(config, credentials, credentials_path).await? {
            return Ok(p);
        }
    } else if profile_id.eq_ignore_ascii_case("anthropic") {
        if let Some(p) = try_resolve_anthropic(config, credentials, credentials_path).await? {
            return Ok(p);
        }
    } else if profile_id.eq_ignore_ascii_case("ollama") {
        return Ok(resolve_ollama(config));
    }

    let profile = require_profile(config, profile_id)?;
    let provider_config =
        provider_config_from_profile(config, credentials, credentials_path, profile).await?;

    Ok(ResolvedRuntimeProvider {
        profile_id: profile.id.clone(),
        provider_kind: profile.provider_kind.clone(),
        provider_config,
    })
}

fn require_profile<'a>(config: &'a AppConfig, profile_id: &str) -> Result<&'a ProviderProfile> {
    config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| {
            AppError::Provider(format!("default profile '{}' does not exist", profile_id))
        })
}

async fn try_resolve_openai(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) = credentials.effective_openai_key() {
        let model = if !config.openai.model.trim().is_empty() {
            config.openai.model.clone()
        } else {
            "gpt-5.6-terra".to_owned()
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
                resolve_openai_oauth_api_key(credentials, credentials_path, profile).await
            {
                let model = if !profile.default_model.trim().is_empty() {
                    profile.default_model.clone()
                } else {
                    config.openai.model.clone()
                };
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

    if let Some(access_token) = credentials.effective_openai_oauth() {
        return Ok(Some(ResolvedRuntimeProvider {
            profile_id: "openai".to_owned(),
            provider_kind: Provider::OpenAI,
            provider_config: ProviderConfig::OpenAI {
                auth: OpenAIAuth::Codex {
                    access_token: access_token.to_owned(),
                },
                model: config.openai.model.clone(),
                base_url: None,
            },
        }));
    }

    Ok(None)
}

async fn try_resolve_anthropic(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) = credentials.effective_anthropic_key() {
        let model = if !config.anthropic.model.trim().is_empty() {
            config.anthropic.model.clone()
        } else {
            "claude-sonnet-5".to_owned()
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
        if profile.provider_kind == Provider::Anthropic && profile.auth_method == AuthMethod::OAuth
        {
            if let Ok(access_token) =
                resolve_anthropic_oauth_api_key(credentials, credentials_path, profile).await
            {
                let model = if !profile.default_model.trim().is_empty() {
                    profile.default_model.clone()
                } else {
                    config.anthropic.model.clone()
                };
                return Ok(Some(ResolvedRuntimeProvider {
                    profile_id: profile.id.clone(),
                    provider_kind: Provider::Anthropic,
                    provider_config: ProviderConfig::Anthropic {
                        auth: AnthropicAuth::OAuth { access_token },
                        model,
                        base_url: profile.base_url.clone(),
                    },
                }));
            }
        }
    }

    if let Some(access_token) = credentials.effective_anthropic_oauth() {
        return Ok(Some(ResolvedRuntimeProvider {
            profile_id: "anthropic".to_owned(),
            provider_kind: Provider::Anthropic,
            provider_config: ProviderConfig::Anthropic {
                auth: AnthropicAuth::OAuth {
                    access_token: access_token.to_owned(),
                },
                model: config.anthropic.model.clone(),
                base_url: None,
            },
        }));
    }

    Ok(None)
}

fn resolve_ollama(config: &AppConfig) -> ResolvedRuntimeProvider {
    let base_url = normalize_ollama_base_url(Some(config.ollama.base_url.as_str()));
    let model = if config.ollama.model.trim().is_empty() {
        "llama3.2:latest".to_owned()
    } else {
        config.ollama.model.clone()
    };
    ResolvedRuntimeProvider {
        profile_id: "ollama".to_owned(),
        provider_kind: Provider::Ollama,
        provider_config: ProviderConfig::Ollama {
            base_url,
            model,
            api_key: None,
        },
    }
}

pub(crate) async fn provider_config_from_profile(
    _config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile: &ProviderProfile,
) -> Result<ProviderConfig> {
    if profile.default_model.trim().is_empty() {
        return Err(AppError::Provider(format!(
            "default profile '{}' has an empty default model",
            profile.id
        )));
    }

    match profile.provider_kind {
        Provider::OpenRouter => {
            if profile.auth_method != AuthMethod::ApiKey {
                return Err(AppError::Validation(
                    "OpenRouter requires API-key authentication".into(),
                ));
            }
            Ok(ProviderConfig::OpenRouter {
                api_key: require_api_key(credentials.profiles.get(&profile.id), &profile.id)?,
                model: profile.default_model.clone(),
                base_url: Some(crate::openrouter_catalog::base_url(profile)?),
            })
        }
        Provider::Ollama => Ok(ProviderConfig::Ollama {
            base_url: normalize_ollama_base_url(profile.base_url.as_deref()),
            model: profile.default_model.clone(),
            api_key: None,
        }),
        Provider::OpenAI => {
            if profile.auth_method == AuthMethod::OAuth {
                let access_token =
                    resolve_openai_oauth_api_key(credentials, credentials_path, profile).await?;
                Ok(ProviderConfig::OpenAI {
                    auth: OpenAIAuth::Codex { access_token },
                    model: profile.default_model.clone(),
                    base_url: None,
                })
            } else {
                let api_key = require_api_key(credentials.profiles.get(&profile.id), &profile.id)?;
                Ok(ProviderConfig::OpenAI {
                    auth: OpenAIAuth::ApiKey { api_key },
                    model: profile.default_model.clone(),
                    base_url: profile.base_url.clone(),
                })
            }
        }
        Provider::Anthropic => {
            let auth = if profile.auth_method == AuthMethod::OAuth {
                let access_token =
                    resolve_anthropic_oauth_api_key(credentials, credentials_path, profile).await?;
                AnthropicAuth::OAuth { access_token }
            } else {
                let api_key = require_api_key(credentials.profiles.get(&profile.id), &profile.id)?;
                AnthropicAuth::ApiKey { api_key }
            };
            Ok(ProviderConfig::Anthropic {
                auth,
                model: profile.default_model.clone(),
                base_url: profile.base_url.clone(),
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
            "default profile '{}' requires an API key",
            profile_id
        )));
    }
    Ok(api_key.to_owned())
}

fn has_openai_oauth_runtime_credentials(secrets: Option<&ProfileSecrets>) -> bool {
    secrets
        .and_then(|secret| secret.access_token.as_deref())
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
}

async fn resolve_openai_oauth_api_key(
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile: &ProviderProfile,
) -> Result<String> {
    let _lock = OAUTH_REFRESH_LOCK.lock().await;
    if credentials_path.exists() {
        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let secrets = credentials.profiles.get(&profile.id);

    let access_token = secrets
        .and_then(|s| s.access_token.as_deref())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let expires_at = secrets.and_then(|s| s.token_expires_at);
    let is_expired = expires_at.is_some_and(|exp| exp <= now);

    if let Some(token) = access_token {
        if !is_expired {
            return Ok(token);
        }

        let refresh_token = secrets
            .and_then(|s| s.refresh_token.as_deref())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);

        if let Some(ref_token) = refresh_token {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|_| AppError::Provider("OAuth refresh is unavailable".to_owned()))?;
            match refresh_access_token(&client, &ref_token).await {
                Ok(new_tokens) => {
                    let mut latest = if credentials_path.exists() {
                        CredentialsConfig::load_from_path(credentials_path)?
                    } else {
                        credentials.clone()
                    };
                    let stored =
                        store_refreshed_tokens(&mut latest, &profile.id, &ref_token, &new_tokens)?;
                    if stored == Stored::Refreshed {
                        latest.save_to_path(credentials_path)?;
                    }
                    *credentials = latest;
                    return Ok(match stored {
                        Stored::Refreshed => new_tokens.access_token,
                        Stored::Adopted(token) => token,
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        "OAuth token refresh failed for profile '{}': {err}; falling back to cached access token",
                        profile.id
                    );
                    return Ok(token);
                }
            }
        }
    }

    Err(AppError::Provider(format!(
        "default profile '{}' is connected with OAuth but no valid credentials were found — please log in again",
        profile.id
    )))
}

async fn resolve_anthropic_oauth_api_key(
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile: &ProviderProfile,
) -> Result<String> {
    let _lock = OAUTH_REFRESH_LOCK.lock().await;
    if credentials_path.exists() {
        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let secrets = credentials.profiles.get(&profile.id);

    let access_token = secrets
        .and_then(|s| s.access_token.as_deref())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let expires_at = secrets.and_then(|s| s.token_expires_at);
    let is_expired = expires_at.is_some_and(|exp| exp <= now);

    if let Some(token) = access_token {
        if !is_expired {
            return Ok(token);
        }

        let refresh_token = secrets
            .and_then(|s| s.refresh_token.as_deref())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);

        if let Some(ref_token) = refresh_token {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .map_err(|_| AppError::Provider("OAuth refresh is unavailable".to_owned()))?;
            match refresh_anthropic_token(&client, &ref_token).await {
                Ok(new_tokens) => {
                    if credentials_path.exists() {
                        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
                    }
                    let stored =
                        store_refreshed_tokens(credentials, &profile.id, &ref_token, &new_tokens)?;
                    if stored == Stored::Refreshed {
                        credentials.save_to_path(credentials_path)?;
                    }
                    return Ok(match stored {
                        Stored::Refreshed => new_tokens.access_token,
                        Stored::Adopted(token) => token,
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        "Anthropic OAuth token refresh failed for profile '{}': {err}; falling back to cached access token",
                        profile.id
                    );
                    return Ok(token);
                }
            }
        }
    }

    Err(AppError::Provider(format!(
        "default profile '{}' is connected with Anthropic OAuth but no valid credentials were found — please log in again",
        profile.id
    )))
}

fn normalize_ollama_base_url(base_url: Option<&str>) -> String {
    let raw = base_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("http://localhost:11434/v1");
    if raw.ends_with("/v1") || raw.ends_with("/v1/") {
        raw.trim_end_matches('/').to_owned()
    } else {
        format!("{}/v1", raw.trim_end_matches('/'))
    }
}

pub fn provider_kind_label(kind: &Provider) -> &'static str {
    match kind {
        Provider::Ollama => "ollama",
        Provider::OpenAI => "openai",
        Provider::Anthropic => "anthropic",
        Provider::OpenRouter => "openrouter",
    }
}

#[cfg(test)]
#[path = "provider_runtime_tests.rs"]
mod tests;
