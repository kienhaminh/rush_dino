pub(crate) mod accounts;
mod config;
mod resolve;
mod subscription_models;
pub(crate) mod subscriptions;

use std::sync::{atomic::Ordering, Arc};

use rushdino_agent::{
    engine::decisions::DecisionsClient, engine_deps::EngineBuildInput, jev::JevClient, AgentConfig,
    AgentEngine, ToolContributor,
};
use rushdino_common::{
    config::{AuthMethod, Provider},
    service_usage::ServiceUsageStore,
    Result,
};
use rushdino_providers::{types::ProviderConfig, ProviderService};

use crate::{
    mcp_manager::McpManager,
    runtime_state::{RuntimeState, RuntimeStatus},
};

pub(crate) use config::{
    provider_config_from_profile_with_cache, provider_kind_label, TokenSourceCache,
};
#[cfg(test)]
pub(crate) use resolve::resolve_default_provider;
#[cfg(test)]
pub use resolve::resolve_selected_provider;
pub(crate) use resolve::{
    resolve_available_profile, resolve_available_subscription, resolve_default_provider_with_deps,
    resolve_selected_provider_with_deps, ProviderResolveDeps, DEFAULT_MAIN_MODEL,
};

struct BlobStoreImageSink(crate::blob_store::SharedBlobStore);

#[async_trait::async_trait]
impl rushdino_agent::images::ImageArtifactSink for BlobStoreImageSink {
    async fn store_image(&self, key: &str, bytes: Vec<u8>) -> Result<()> {
        let content_type = crate::blob_store::guess_content_type(key);
        self.0
            .put(key, bytes::Bytes::from(bytes), content_type)
            .await?;
        Ok(())
    }
}

#[derive(Debug)]
pub struct ResolvedRuntimeProvider {
    pub profile_id: String,
    pub provider_kind: Provider,
    pub provider_config: ProviderConfig,
}

/// Reload configuration and rebuild the agent engine.
pub async fn refresh_runtime_from_disk(
    runtime: &RuntimeState,
    mcp_manager: Option<&McpManager>,
) -> Result<()> {
    let _refresh = runtime.refresh_lock.lock().await;
    let guard = runtime.config_store().lock_write().await?;
    let config = Arc::new(guard.load_config()?);
    let credentials = guard.load_credentials_with_env()?;
    drop(guard);
    runtime.update_redactor(&credentials);
    let mut status = RuntimeStatus::default();
    let resolve_res = resolve_default_provider_with_deps(
        config.as_ref(),
        &credentials,
        runtime.credentials_path(),
        ProviderResolveDeps {
            catalogs: Some(runtime.catalogs()),
            cli_providers: Some(runtime.cli_providers()),
            token_sources: Some(runtime.token_sources()),
        },
    )
    .await;

    match resolve_res {
        Ok(resolved) => {
            // Re-read credentials after `resolve` in case OAuth token rotation persisted new secrets.
            let credentials = runtime
                .config_store()
                .load_credentials_with_env_cached()
                .map(|c| (*c).clone())
                .unwrap_or(credentials);
            runtime.update_redactor_from_env_credentials(&credentials);
            let pool = runtime.pool();
            let service_usage = Arc::new(ServiceUsageStore::new(pool.clone()));
            let provider = Arc::new(ProviderService::from_config(&resolved.provider_config)?);

            let jev = credentials
                .typesafe_api_key
                .as_deref()
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .and_then(|key| {
                    JevClient::new(key)
                        .inspect_err(|_| tracing::warn!("could not initialize Jev for Dreaming"))
                        .ok()
                        .map(|client| Arc::new(client.with_usage_store(service_usage.clone())))
                });
            let decisions = credentials
                .openai_decisions_api_key
                .as_deref()
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .and_then(|key| {
                    DecisionsClient::new(key)
                        .inspect_err(|_| {
                            tracing::warn!("could not initialize OpenAI Decisions for Dreaming")
                        })
                        .ok()
                })
                .map(|client| Arc::new(client.with_usage_store(service_usage.clone())));

            let auth_method = if provider.is_cli_headless() {
                AuthMethod::Cli
            } else {
                match resolved.provider_kind {
                    // OpenAI and Anthropic connect only by subscription sign-in (or CLI handled above).
                    Provider::OpenAI | Provider::Anthropic => AuthMethod::OAuth,
                    Provider::Antigravity => AuthMethod::Cli,
                    Provider::OpenRouter | Provider::OpenCode | Provider::Vercel => {
                        AuthMethod::ApiKey
                    }
                }
            };
            let agent_config = AgentConfig {
                tool_evaluation: config.agent.jev && config.agent.tool_evaluation,
                acknowledge_tool_work: config.agent.acknowledge_tool_work,
                thinking_level: config
                    .agent
                    .thinking_level
                    .as_deref()
                    .and_then(rushdino_providers::types::ThinkingLevel::parse)
                    .unwrap_or(rushdino_providers::types::ThinkingLevel::Medium),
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
                context_window_lookup: Some(runtime.catalogs().context_window_lookup()),
                ..AgentConfig::default()
            };
            runtime.browser().set_config(config.browser.clone());
            let audio_transcriber =
                Arc::new(crate::audio_transcribe::AudioTranscriptionService::new(
                    runtime.config_store().clone(),
                ));
            let tool_contributors: Vec<Arc<dyn ToolContributor>> =
                vec![Arc::new(crate::agent_tools::ServerCoreToolContributor {
                    pool: runtime.pool(),
                    channel_platforms: runtime.channel_platforms_slot(),
                    channel_outbox: runtime.channel_outbox_notify().clone(),
                    data_dir: config.data_dir.clone(),
                    browser: Some(runtime.browser().clone()),
                    audio_transcriber: Some(audio_transcriber.clone()),
                })];
            let engine_inner = AgentEngine::new(
                EngineBuildInput {
                    provider,
                    pool: pool.clone(),
                    home_dir: config.data_dir.clone(),
                    tinyfish_api_key: credentials.tinyfish_api_key.clone(),
                    tinyfish_search_endpoint: config.tinyfish_search_endpoint.clone(),
                    allowed_external_hosts: config.security.allowed_external_hosts.clone(),
                    gemini_api_key: credentials.gemini_api_key.clone(),
                    config: agent_config,
                    runtime: runtime.agent_runtime(),
                    system_broker: runtime.system_broker(),
                    jev,
                    decisions,
                    tracing_config: config.tracing.clone(),
                    trace_secrets: credentials.secret_values(),
                    shared_redactor: Some(runtime.redactor().clone()),
                    safety: runtime.safety().clone(),
                    capabilities: config.capabilities.clone(),
                    background: Some(Arc::new(runtime.background_choices())),
                    background_processes: runtime.background_processes().clone(),
                    tool_contributors,
                    attachment_hydrator: Some(Arc::new(
                        crate::attachment_hydrator::ServerAttachmentHydrator::new(
                            pool.clone(),
                            config.data_dir.clone(),
                            audio_transcriber,
                        )
                        .with_blob_store(runtime.blob_store().clone()),
                    )),
                    image_artifact_sink: runtime.blob_store().is_remote().then(|| {
                        Arc::new(BlobStoreImageSink(runtime.blob_store().clone()))
                            as Arc<dyn rushdino_agent::images::ImageArtifactSink>
                    }),
                    thinking_level_override: Some(runtime.thinking_level_override.clone()),
                },
                provider_kind_label(&resolved.provider_kind).to_owned(),
                auth_method,
            )?;
            engine_inner.set_live_stream_bus(runtime.live_stream_bus());
            engine_inner.hydrate_bots().await?;
            let platforms = runtime.channel_platforms_slot();
            let config_store = runtime.config_store().clone();
            let cleanup_pool = runtime.pool();
            engine_inner
                .agent_manager()
                .set_deletion_hook(Arc::new(move |bot_id| {
                    let platforms = platforms.clone();
                    let config_store = config_store.clone();
                    let pool = cleanup_pool.clone();
                    Box::pin(async move {
                        if let Some(platform) = platforms
                            .get()
                            .and_then(|registry| registry.get("telegram"))
                        {
                            platform
                                .cleanup_deleted_bot(&pool, &config_store, &bot_id)
                                .await?;
                        }
                        Ok(())
                    })
                }));
            // Re-register MCP and connected Local Client tools into the fresh engine's tool registry.
            if let Some(mgr) = mcp_manager {
                mgr.register_into(&engine_inner.tool_registry);
            }
            runtime
                .client_gateway()
                .attach_registry(&engine_inner.tool_registry);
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
            // Re-read config and credentials under ConfigWriteGuard so concurrent non-reload
            // config/thinking_level updates are never overwritten by a stale snapshot.
            let publish_guard = runtime.config_store().lock_write().await?;
            let latest_config = Arc::new(publish_guard.load_config()?);
            let latest_credentials = publish_guard.load_credentials_with_env()?;
            runtime.update_redactor(&latest_credentials);
            runtime.sync_thinking_level(&latest_config);
            runtime.safety().set_limits(latest_config.limits.clone());
            runtime
                .safety()
                .set_notifications(latest_config.notifications.clone());
            runtime.update_available(latest_config, engine, status);
            drop(publish_guard);
            runtime.agent_runtime().commit_notifier().notify_all();
        }
        Err(err) => {
            if let Some(previous) = runtime.engine_opt() {
                previous.stop_background_work().await;
            }
            status.unavailable_error = Some(err.to_string());
            tracing::info!("provider connection required: {err}");
            let publish_guard = runtime.config_store().lock_write().await?;
            let latest_config = Arc::new(publish_guard.load_config()?);
            let latest_credentials = publish_guard.load_credentials_with_env()?;
            runtime.update_redactor(&latest_credentials);
            runtime.sync_thinking_level(&latest_config);
            runtime.safety().set_limits(latest_config.limits.clone());
            runtime
                .safety()
                .set_notifications(latest_config.notifications.clone());
            runtime.update_unavailable(latest_config, status);
            drop(publish_guard);
            runtime.agent_runtime().commit_notifier().notify_all();
        }
    }

    Ok(())
}
