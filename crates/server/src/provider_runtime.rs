use std::{path::Path, sync::Arc};

use rushdino_agent::{
    engine_deps::EngineBuildInput, AgentConfig, AgentEngine, KnowledgeGraphAccess,
};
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

#[derive(Debug)]
pub struct ResolvedRuntimeProvider {
    pub profile_id: String,
    pub provider_kind: Provider,
    pub provider_config: ProviderConfig,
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

/// Reload configuration and rebuild the agent engine.
pub async fn refresh_runtime_from_disk(
    runtime: &RuntimeState,
    mcp_manager: Option<&McpManager>,
) -> Result<()> {
    let _refresh = runtime.refresh_lock.lock().await;
    let config = Arc::new(AppConfig::load_from_path(runtime.config_path())?);
    let credentials =
        CredentialsConfig::load_from_path(runtime.credentials_path())?.with_env_fallbacks();
    let mut status = RuntimeStatus::default();
    let resolve_res = crate::background_choice::resolve(
        config.as_ref(),
        runtime.credentials_path(),
        runtime.pool().as_ref(),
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
                let kill = runtime.orchestration().safety.kill_switch.clone();
                let spans = background_spans.clone();
                let service = KnowledgeGraphService::new(
                    (*pool).clone(),
                    provider.clone(),
                    config.knowledge_graph.clone(),
                )
                .with_chat_hook(Arc::new(move |provider, request| {
                    let kill = kill.clone();
                    let spans = spans.clone();
                    Box::pin(async move {
                        rushdino_agent::safety::guarded::killable(
                            kill,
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
                ProviderConfig::OpenRouter { .. }
                | ProviderConfig::OpenCode { .. }
                | ProviderConfig::Vercel { .. } => AuthMethod::ApiKey,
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
                    model_selection: config.effective_model_selection(&credentials),
                    tool_evaluation: config.agent.tool_evaluation,
                    acknowledge_tool_work: config.agent.acknowledge_tool_work,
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
                    pinned_instructions_max_chars: config.prompt.pinned_instructions_max_chars,
                    declined_question_hours: config.dreaming.declined_question_hours,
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
                    safety: runtime.orchestration().safety.clone(),
                    capabilities: config.capabilities.clone(),
                    background: Some(Arc::new(runtime.background_choices())),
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

            status.effective_profile_id = Some(resolved.profile_id);
            status.effective_provider_kind = Some(resolved.provider_kind);
            status.unavailable_error = None;
            status.chat_ready = true;
            runtime.update_available(config, engine, knowledge_graph_service, status);
        }
        Err(err) => {
            if let Some(previous) = runtime.engine_opt() {
                previous.stop_background_work().await;
            }
            status.unavailable_error = Some(err.to_string());
            tracing::info!("provider connection required: {err}");
            runtime.update_unavailable(config, status);
        }
    }

    Ok(())
}

pub async fn resolve_first_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<ResolvedRuntimeProvider> {
    let mut first_error = None;
    for profile in &config.profiles {
        match resolve_profile_provider(config, credentials, credentials_path, &profile.id).await {
            Ok(resolved) => return Ok(resolved),
            Err(err) => first_error = first_error.or(Some(err)),
        }
    }
    if let Some(resolved) = try_resolve_openai(config, credentials, credentials_path).await? {
        return Ok(resolved);
    }
    if let Some(resolved) = try_resolve_anthropic(config, credentials, credentials_path).await? {
        return Ok(resolved);
    }
    Err(first_error.unwrap_or_else(|| AppError::Provider("Connect a provider to start".to_owned())))
}

pub async fn resolve_selected_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    let mut resolved =
        resolve_profile_provider(config, credentials, credentials_path, profile_id).await?;
    if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
        let (profile, mut catalog) =
            crate::routes::providers::load_profile_catalog(config, profile_id)?;
        if profile.provider_kind == Provider::OpenRouter
            && model != profile.default_model
            && catalog.is_empty()
        {
            catalog = crate::openrouter_catalog::OpenRouterCatalog::new(config.data_dir.clone())
                .models(&profile, false)
                .await?
                .models;
        }
        if profile.provider_kind == Provider::Vercel
            && model != profile.default_model
            && catalog.is_empty()
        {
            catalog = crate::vercel_catalog::VercelCatalog::new(config.data_dir.clone())
                .models(&profile, false)
                .await?
                .models;
        }
        if profile.provider_kind == Provider::OpenCode
            && model != profile.default_model
            && !catalog.iter().any(|entry| entry.id == model)
        {
            catalog = crate::opencode_catalog::OpenCodeCatalog::new(
                config.data_dir.clone(),
                config.opencode_metadata_url.clone(),
            )
            .models(&profile, false)
            .await?
            .models;
            if let ProviderConfig::OpenCode { routes, .. } = &mut resolved.provider_config {
                *routes = crate::opencode_catalog::cached_routes(&config.data_dir, &profile);
            }
        }
        if model != profile.default_model && !catalog.iter().any(|entry| entry.id == model) {
            return Err(AppError::Validation(format!(
                "Model '{model}' is unavailable for this provider"
            )));
        }
        match &mut resolved.provider_config {
            ProviderConfig::OpenAI {
                model: selected, ..
            }
            | ProviderConfig::Anthropic {
                model: selected, ..
            }
            | ProviderConfig::Ollama {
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
    Ok(resolved)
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
        .ok_or_else(|| AppError::Provider(format!("provider '{}' does not exist", profile_id)))
}

async fn try_resolve_openai(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) =
        credentials.secret_for(&config.profiles, &Provider::OpenAI, &AuthMethod::ApiKey)
    {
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
                rushdino_auth::valid_access_token(profile, credentials, credentials_path).await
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

    Ok(None)
}

async fn try_resolve_anthropic(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<Option<ResolvedRuntimeProvider>> {
    if let Some(api_key) =
        credentials.secret_for(&config.profiles, &Provider::Anthropic, &AuthMethod::ApiKey)
    {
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
                rushdino_auth::valid_access_token(profile, credentials, credentials_path).await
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
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile: &ProviderProfile,
) -> Result<ProviderConfig> {
    if profile.default_model.trim().is_empty() {
        return Err(AppError::Provider(format!(
            "provider '{}' has an empty default model",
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
        Provider::OpenCode => {
            if profile.auth_method != AuthMethod::ApiKey {
                return Err(AppError::Validation(
                    "OpenCode requires API-key authentication".into(),
                ));
            }
            Ok(ProviderConfig::OpenCode {
                api_key: require_api_key(credentials.profiles.get(&profile.id), &profile.id)?,
                model: profile.default_model.clone(),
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
                model: profile.default_model.clone(),
                base_url: Some(crate::vercel_catalog::base_url(profile)?),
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
                    rushdino_auth::valid_access_token(profile, credentials, credentials_path)
                        .await?;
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
                    rushdino_auth::valid_access_token(profile, credentials, credentials_path)
                        .await?;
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
            "provider '{}' requires an API key",
            profile_id
        )));
    }
    Ok(api_key.to_owned())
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
        Provider::OpenCode => "opencode",
        Provider::Vercel => "vercel",
    }
}
