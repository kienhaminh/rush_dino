//! Main model admission shared by chat transports, with explicit request overrides kept local.
use rushdino_agent::engine::AssistantRunOverrides;
use rushdino_common::CredentialsConfig;
use rushdino_providers::{types::ThinkingLevel, ProviderService};

use crate::{
    provider_runtime::{provider_kind_label, resolve_selected_provider},
    runtime_state::RuntimeState,
    state::AppState,
};

pub(crate) async fn resolve_main_run_overrides(
    runtime: &RuntimeState,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let resolved = runtime.background_choices().resolve().await?;
    let provider = ProviderService::from_config(&resolved.provider_config)?;
    let model_routing = rushdino_agent::model_routing::RoutingPolicy::new(
        &runtime.config().agent.model_routing,
        &provider,
        &resolved.profile_id,
        thinking_mode.clone(),
    );
    Ok(AssistantRunOverrides {
        model_routing,
        model: Some(provider.model().to_owned()),
        provider: Some(std::sync::Arc::new(provider)),
        provider_name: Some(provider_kind_label(&resolved.provider_kind).to_owned()),
        profile_id: Some(resolved.profile_id),
        thinking_level: thinking_mode,
        ..AssistantRunOverrides::default()
    })
}

pub(crate) async fn resolve_run_overrides(
    state: &AppState,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    resolve_runtime_run_overrides(state.runtime.as_ref(), profile_id, model, thinking_mode).await
}

pub(crate) async fn resolve_runtime_run_overrides(
    runtime: &RuntimeState,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let config = runtime.config();
    let main_bot = runtime.engine_opt().map(|e| e.agent_manager().get_main());
    let requested_profile = profile_id
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            main_bot
                .as_ref()
                .and_then(|bot| bot.profile_id.clone())
                .filter(|value| !value.trim().is_empty())
        });
    let requested_model = model
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            main_bot
                .as_ref()
                .and_then(|bot| bot.model.clone())
                .filter(|value| !value.trim().is_empty())
        });
    let effective_thinking = thinking_mode
        .or_else(|| main_bot.as_ref().and_then(|bot| bot.effort.clone()));
    if requested_profile.is_none() && requested_model.is_none() {
        return resolve_main_run_overrides(runtime, effective_thinking).await;
    }
    let profile_id = match &requested_profile {
        Some(profile_id) => profile_id.clone(),
        None => runtime.background_choices().resolve().await?.profile_id,
    };
    let model = requested_model.or_else(|| config.chat_model_for(&profile_id).map(str::to_owned));
    resolve_profile_override(
        config.as_ref(),
        runtime.credentials_path(),
        &profile_id,
        model.as_deref(),
        effective_thinking,
    )
    .await
}

pub(crate) async fn resolve_profile_override(
    config: &rushdino_common::AppConfig,
    credentials_path: &std::path::Path,
    profile_id: &str,
    model: Option<&str>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let mut credentials = CredentialsConfig::load_from_path(credentials_path)?;
    let resolved = resolve_selected_provider(
        config,
        &mut credentials,
        credentials_path,
        profile_id,
        model,
    )
    .await?;
    let provider = ProviderService::from_config(&resolved.provider_config)?;
    let model = provider.model().to_owned();
    if let Some(level) = &thinking_mode {
        let known = rushdino_providers::catalog::get_static_models(resolved.provider_kind.clone())
            .iter()
            .any(|entry| entry.id == model);
        if known
            && !matches!(level, ThinkingLevel::Off | ThinkingLevel::Adaptive)
            && !rushdino_providers::catalog::reasoning_efforts(&resolved.provider_kind, &model)
                .contains(level)
        {
            return Err(rushdino_common::AppError::Validation(format!(
                "Model {model} does not support reasoning effort {}",
                level.as_str()
            )));
        }
    }

    Ok(AssistantRunOverrides {
        provider: Some(std::sync::Arc::new(provider)),
        provider_name: Some(provider_kind_label(&resolved.provider_kind).to_owned()),
        model: Some(model),
        profile_id: Some(resolved.profile_id),
        thinking_level: thinking_mode,
        selected_skills: Vec::new(),
        model_routing: None,
        permission_policy: Default::default(),
        permission_task: None,
        mission_id: None,
        oversight: None,
        recovery_attempt: 0,
    })
}

#[cfg(test)]
#[path = "run_overrides_tests.rs"]
mod tests;
