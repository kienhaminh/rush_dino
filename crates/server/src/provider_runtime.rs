use std::{
    path::Path,
    sync::{atomic::Ordering, Arc},
};

use rushdino_agent::{
    engine_deps::EngineBuildInput, tool_registry::Tool, AgentConfig, AgentEngine,
};
use rushdino_common::jev::JevClient;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    service_usage::ServiceUsageStore,
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::{
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
    ProviderService,
};

use crate::{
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
    for token in credentials.telegram_bot_tokens.values() {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            secrets.push(trimmed.to_owned());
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
    let _config = runtime.config_write_lock.lock().await;
    let file_lock = runtime.lock_config_file().await?;
    let config = Arc::new(AppConfig::load_from_path(runtime.config_path())?);
    let credentials =
        CredentialsConfig::load_from_path(runtime.credentials_path())?.with_env_fallbacks();
    drop(file_lock);
    let mut status = RuntimeStatus::default();
    let resolve_res =
        crate::background_choice::resolve(config.as_ref(), runtime.credentials_path()).await;

    match resolve_res {
        Ok(resolved) => {
            let pool = runtime.pool();
            let service_usage = Arc::new(ServiceUsageStore::new(pool.clone()));
            let provider = Arc::new(ProviderService::from_config(&resolved.provider_config)?);

            let review_jev = credentials
                .typesafe_api_key
                .clone()
                .filter(|key| !key.trim().is_empty())
                .map(|key| {
                    #[cfg(feature = "test-support")]
                    if let Some(client) = runtime.test_jev.load_full() {
                        return Ok(Arc::new(
                            (*client).clone().with_usage_store(service_usage.clone()),
                        ));
                    }
                    JevClient::new(key)
                        .map(|client| Arc::new(client.with_usage_store(service_usage.clone())))
                })
                .transpose()?;
            let jev = if config.agent.jev {
                review_jev.clone()
            } else {
                None
            };

            let auth_method = match &resolved.provider_config {
                ProviderConfig::OpenRouter { .. }
                | ProviderConfig::OpenCode { .. }
                | ProviderConfig::Vercel { .. } => AuthMethod::ApiKey,
                ProviderConfig::OpenAI { auth, .. } => match auth {
                    OpenAIAuth::ApiKey { .. } => AuthMethod::ApiKey,
                    OpenAIAuth::Codex { .. } => AuthMethod::OAuth,
                },
                ProviderConfig::Anthropic { auth, .. } => match auth {
                    AnthropicAuth::ApiKey { .. } => AuthMethod::ApiKey,
                    AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. } => {
                        AuthMethod::OAuth
                    }
                },
            };
            let agent_config = {
                use rushdino_agent::memory_bootstrap::{
                    DEFAULT_BOOTSTRAP_MAX_CHARS, DEFAULT_BOOTSTRAP_TOTAL_MAX_CHARS,
                };
                AgentConfig {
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
                    max_context_tokens: config
                        .agent
                        .max_context_tokens
                        .unwrap_or(rushdino_providers::catalog::DEFAULT_CONTEXT_CAP),
                    max_iterations: config
                        .agent
                        .max_iterations
                        .unwrap_or(AgentConfig::default().max_iterations),
                    repeated_tool_calls: config.limits.repeated_tool_calls,
                    compaction: config.compaction.clone(),
                    pinned_instructions_max_chars: config.prompt.pinned_instructions_max_chars,
                    auto_recovery: config.agent.auto_recovery,
                    ..AgentConfig::default()
                }
            };
            let extra_tools: Vec<Arc<dyn Tool>> = vec![
                Arc::new(crate::agent_backend_tools::SpaceOpsTool::new(
                    pool.clone(),
                    runtime.agent_runtime(),
                    runtime.spaces().cloned(),
                    config.data_dir.clone(),
                )),
                Arc::new(crate::agent_backend_tools::CapabilitiesTool::new(
                    runtime.config_path().to_path_buf(),
                    runtime.credentials_path().to_path_buf(),
                    Some(resolved.profile_id.clone()),
                    Some(resolved.provider_kind.clone()),
                )),
            ];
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
                    jev,
                    review_jev,
                    tracing_config: config.tracing.clone(),
                    trace_secrets: collect_trace_secrets(&credentials),
                    safety: runtime.safety().clone(),
                    capabilities: config.capabilities.clone(),
                    background: Some(Arc::new(runtime.background_choices())),
                    background_processes: runtime.background_processes().clone(),
                    extra_tools,
                },
                provider_kind_label(&resolved.provider_kind).to_owned(),
                auth_method,
            )?;
            engine_inner.set_thinking_level_override_arc(runtime.thinking_level_override.clone());
            engine_inner.hydrate_bots().await?;
            // Re-register MCP tools into the fresh engine's tool registry.
            if let Some(mgr) = mcp_manager {
                mgr.register_into(&engine_inner.tool_registry);
            }
            if let Some(spaces) = runtime.spaces() {
                spaces.register_into_engine(&engine_inner);
            }
            let engine = Arc::new(engine_inner);
            if let Some(previous) = runtime.engine_opt() {
                previous.stop_background_work().await;
            }
            if runtime.engine_background_enabled.load(Ordering::Acquire) {
                engine.start_background_work();
            }

            status.effective_profile_id = Some(resolved.profile_id);
            status.effective_provider_kind = Some(resolved.provider_kind);
            status.unavailable_error = None;
            status.chat_ready = true;
            runtime.update_available(config, engine, status);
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

pub(crate) use rushdino_providers::catalog::{DEFAULT_ANTHROPIC_MODEL, DEFAULT_MAIN_MODEL};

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
        crate::routes::providers::load_profile_catalog(config, profile_id)?;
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
pub(crate) fn accepts_unlisted_models(profile: &ProviderProfile) -> bool {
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
pub async fn resolve_profile_model(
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
        Provider::OpenAI => {
            if profile.auth_method == AuthMethod::OAuth {
                let access_token =
                    rushdino_auth::valid_access_token(profile, credentials, credentials_path)
                        .await?;
                Ok(ProviderConfig::OpenAI {
                    auth: OpenAIAuth::Codex { access_token },
                    model: model.clone(),
                    base_url: None,
                })
            } else {
                let api_key = require_api_key(credentials.profiles.get(&profile.id), &profile.id)?;
                Ok(ProviderConfig::OpenAI {
                    auth: OpenAIAuth::ApiKey { api_key },
                    model: model.clone(),
                    base_url: profile.base_url.clone(),
                })
            }
        }
        Provider::Anthropic => {
            let auth = if profile.auth_method == AuthMethod::OAuth {
                rushdino_auth::valid_access_token(profile, credentials, credentials_path).await?;
                AnthropicAuth::OAuthProfile {
                    profile: profile.clone(),
                    credentials_path: credentials_path.to_owned(),
                }
            } else {
                let api_key = require_api_key(credentials.profiles.get(&profile.id), &profile.id)?;
                AnthropicAuth::ApiKey { api_key }
            };
            Ok(ProviderConfig::Anthropic {
                auth,
                model: model.clone(),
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

pub fn provider_kind_label(kind: &Provider) -> &'static str {
    match kind {
        Provider::OpenAI => "openai",
        Provider::Anthropic => "anthropic",
        Provider::OpenRouter => "openrouter",
        Provider::OpenCode => "opencode",
        Provider::Vercel => "vercel",
    }
}
