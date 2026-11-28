mod config;
mod resolve;

use std::sync::{atomic::Ordering, Arc};

use rushdino_agent::{
    engine_deps::EngineBuildInput, tool_registry::Tool, AgentConfig, AgentEngine,
};
use rushdino_common::jev::JevClient;
use rushdino_common::{
    config::{AuthMethod, Provider},
    service_usage::ServiceUsageStore,
    AppConfig, CredentialsConfig, Result,
};
use rushdino_providers::{
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
    ProviderService,
};

use crate::{
    mcp_manager::McpManager,
    runtime_state::{RuntimeState, RuntimeStatus},
};

pub(crate) use config::provider_config_from_profile;
pub use config::provider_kind_label;
pub(crate) use resolve::{profile_model, resolve_default_provider, DEFAULT_MAIN_MODEL};
pub use resolve::{resolve_profile_provider, resolve_selected_provider};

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
            let extra_tools: Vec<Arc<dyn Tool>> = crate::agent_tools::build_core_backend_tools(
                runtime.spaces().cloned(),
                runtime.config_path().to_path_buf(),
                runtime.credentials_path().to_path_buf(),
                Some(resolved.profile_id.clone()),
                Some(resolved.provider_kind.clone()),
            );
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
