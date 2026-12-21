//! Main model admission shared by chat transports, with explicit request overrides kept local.
use rushdino_agent::engine::AssistantRunOverrides;
#[cfg(test)]
use rushdino_common::CredentialsConfig;
use rushdino_providers::{types::ThinkingLevel, ProviderService};

#[cfg(test)]
use crate::gateway_catalog::GatewayCatalogs;
use crate::{
    provider_runtime::{
        provider_kind_label, resolve_selected_provider_with_deps, ProviderResolveDeps,
    },
    runtime_state::RuntimeState,
};

pub(crate) async fn resolve_main_run_overrides(
    runtime: &RuntimeState,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let resolved = runtime.background_choices().resolve().await?;
    let provider = ProviderService::from_config(&resolved.provider_config)?;
    Ok(AssistantRunOverrides {
        model: Some(provider.model().to_owned()),
        provider: Some(std::sync::Arc::new(provider)),
        provider_name: Some(provider_kind_label(&resolved.provider_kind).to_owned()),
        profile_id: Some(resolved.profile_id),
        thinking_level: thinking_mode,
        ..AssistantRunOverrides::default()
    })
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
    let requested_model = model.filter(|value| !value.trim().is_empty()).or_else(|| {
        main_bot
            .as_ref()
            .and_then(|bot| bot.model.clone())
            .filter(|value| !value.trim().is_empty())
    });
    let effective_thinking =
        thinking_mode.or_else(|| main_bot.as_ref().and_then(|bot| bot.effort.clone()));
    if requested_profile.is_none() && requested_model.is_none() {
        return resolve_main_run_overrides(runtime, effective_thinking).await;
    }
    let profile_id = match &requested_profile {
        Some(profile_id) => profile_id.clone(),
        None => runtime.background_choices().resolve().await?.profile_id,
    };
    // Let the ChatGPT resolver check a saved choice against the supported models.
    // An explicit request still goes through strict model validation.
    let chatgpt = profile_id == "cli:codex"
        || config.profiles.iter().any(|p| {
            p.id == profile_id && p.provider_kind == rushdino_common::config::Provider::OpenAI
        });
    let model = if chatgpt {
        requested_model
    } else {
        requested_model.or_else(|| config.chat_model_for(&profile_id).map(str::to_owned))
    };
    let credentials = runtime.config_store().load_credentials_with_env_cached()?;
    let resolved = resolve_selected_provider_with_deps(
        config.as_ref(),
        credentials.as_ref(),
        runtime.credentials_path(),
        ProviderResolveDeps {
            catalogs: Some(runtime.catalogs()),
            cli_providers: Some(runtime.cli_providers()),
            token_sources: Some(runtime.token_sources()),
        },
        &profile_id,
        model.as_deref(),
    )
    .await?;
    runtime.update_redactor_from_env_credentials(&credentials);
    build_run_overrides(resolved, effective_thinking)
}

#[cfg(test)]
pub(crate) async fn resolve_profile_override(
    config: &rushdino_common::AppConfig,
    credentials_path: &std::path::Path,
    profile_id: &str,
    model: Option<&str>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    resolve_profile_override_with_catalogs(
        config,
        credentials_path,
        None,
        None,
        profile_id,
        model,
        thinking_mode,
    )
    .await
}

#[cfg(test)]
pub(crate) async fn resolve_profile_override_with_catalogs(
    config: &rushdino_common::AppConfig,
    credentials_path: &std::path::Path,
    catalogs: Option<&GatewayCatalogs>,
    redactor: Option<&rushdino_security::SecretRedactor>,
    profile_id: &str,
    model: Option<&str>,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
    let credentials = CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
    let resolved = resolve_selected_provider_with_deps(
        config,
        &credentials,
        credentials_path,
        ProviderResolveDeps {
            catalogs,
            ..ProviderResolveDeps::default()
        },
        profile_id,
        model,
    )
    .await?;
    if let Some(redactor) = redactor {
        crate::runtime_state::update_redactor_secrets(redactor, &credentials);
    }
    build_run_overrides(resolved, thinking_mode)
}

fn build_run_overrides(
    resolved: crate::provider_runtime::ResolvedRuntimeProvider,
    thinking_mode: Option<ThinkingLevel>,
) -> rushdino_common::Result<AssistantRunOverrides> {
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
        ephemeral_context: Vec::new(),
        mission_id: None,
        operator_source: None,
        recovery_attempt: 0,
        outside_sources: Vec::new(),
    })
}

#[cfg(test)]
#[path = "run_overrides_tests.rs"]
mod tests;
