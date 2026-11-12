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
    Ok(AssistantRunOverrides {
        model_selection: Some(rushdino_common::config::ModelSelection::Manual),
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
    let mut overrides = AssistantRunOverrides {
        thinking_level: thinking_mode.clone(),
        ..AssistantRunOverrides::default()
    };

    let config = runtime.config();
    let requested_profile = profile_id.filter(|value| !value.trim().is_empty());
    if requested_profile.is_some() || model.is_some() {
        overrides.model_selection = Some(if model.is_some() {
            rushdino_common::config::ModelSelection::Manual
        } else {
            rushdino_common::config::ModelSelection::Auto
        });
    }
    if requested_profile.is_none() && model.is_none() {
        return resolve_main_run_overrides(runtime, thinking_mode).await;
    }
    let profile_id = match &requested_profile {
        Some(profile_id) => profile_id.clone(),
        None => runtime.background_choices().resolve().await?.profile_id,
    };
    let model = model.or_else(|| config.chat_model_for(&profile_id).map(str::to_owned));
    let profile_overrides = resolve_profile_override(
        config.as_ref(),
        runtime.credentials_path(),
        &profile_id,
        model.as_deref(),
        thinking_mode,
    )
    .await?;
    overrides.provider = profile_overrides.provider;
    overrides.provider_name = profile_overrides.provider_name;
    overrides.model = profile_overrides.model;
    // Persist the resolved profile even when it came from BackgroundChoices.
    // Durable child Project runs must be able to replay the same provider after
    // this foreground run has ended and its in-memory Provider is gone.
    overrides.profile_id = profile_overrides.profile_id;
    Ok(overrides)
}

/// Project requests run later in the inbox, so pin the profile resolved when
/// the request was admitted. The UI's automatic/manual choice and model must
/// not be replaced by whichever profile Main selects before execution.
pub(crate) async fn resolve_project_run_overrides(
    state: &AppState,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    resolve_runtime_project_run_overrides(state.runtime.as_ref(), profile_id, model, thinking_mode)
        .await
}

pub(crate) async fn resolve_runtime_project_run_overrides(
    runtime: &RuntimeState,
    profile_id: Option<String>,
    model: Option<String>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let requested_profile = profile_id
        .as_deref()
        .is_some_and(|profile_id| !profile_id.trim().is_empty());
    let explicit_model = model.is_some();
    let mut overrides =
        resolve_runtime_run_overrides(runtime, profile_id, model, thinking_mode).await?;
    if overrides.profile_id.is_none() {
        overrides.profile_id = Some(runtime.background_choices().resolve().await?.profile_id);
    }
    if explicit_model && !requested_profile {
        overrides.model_selection = Some(rushdino_common::config::ModelSelection::Manual);
    }
    Ok(overrides)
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
        model_selection: None,
        provider: Some(std::sync::Arc::new(provider)),
        provider_name: Some(provider_kind_label(&resolved.provider_kind).to_owned()),
        model: Some(model),
        profile_id: Some(resolved.profile_id),
        thinking_level: thinking_mode,
        selected_skills: Vec::new(),
        permission_policy: Default::default(),
        permission_task: None,
    })
}

#[cfg(test)]
#[path = "run_overrides_tests.rs"]
mod tests;
