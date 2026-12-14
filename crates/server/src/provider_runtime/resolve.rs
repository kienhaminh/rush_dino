use std::path::Path;

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile, RemoteMode},
    AppConfig, AppError, CredentialsConfig, Result,
};

use super::{
    config::{provider_config_from_profile_with_cache, TokenSourceCache},
    subscription_models::{SubscriptionModelsCache, SubscriptionModelsOutcome},
    ResolvedRuntimeProvider,
};
use rushdino_providers::types::ProviderConfig;

use rushdino_providers::catalog::DEFAULT_ANTHROPIC_MODEL;
pub(crate) use rushdino_providers::catalog::DEFAULT_MAIN_MODEL;

#[derive(Default, Clone, Copy)]
pub(crate) struct ProviderResolveDeps<'a> {
    pub catalogs: Option<&'a crate::gateway_catalog::GatewayCatalogs>,
    pub cli_providers: Option<&'a crate::cli_providers::CliProvidersCache>,
    pub token_sources: Option<&'a TokenSourceCache>,
}

#[cfg(test)]
pub(crate) async fn resolve_default_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<ResolvedRuntimeProvider> {
    resolve_default_provider_with_deps(
        config,
        credentials,
        credentials_path,
        ProviderResolveDeps::default(),
    )
    .await
}

pub(crate) async fn resolve_default_provider_with_deps(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
) -> Result<ResolvedRuntimeProvider> {
    if let Some(choice) = &config.chat_model_choice {
        if let Some(saved) = config.profiles.iter().find(|p| p.id == choice.profile_id) {
            // Preserve explicit refusals for unsupported authentication and endpoints.
            saved.require_usable()?;
        }
        if choice.profile_id == "cli:opencode" {
            return crate::cli_providers::resolve_cli_provider(
                config,
                deps.cli_providers,
                &choice.profile_id,
                None,
            )
            .await;
        }
    }
    match select_subscription(config, credentials, credentials_path, deps, true).await {
        Ok(resolved) => Ok(resolved),
        Err(no_subscription) => {
            if config.remote.mode != RemoteMode::Off {
                return Err(no_subscription);
            }
            // A locally configured OpenCode CLI can still bootstrap the foreground engine.
            crate::cli_providers::resolve_cli_provider(
                config,
                deps.cli_providers,
                "cli:opencode",
                None,
            )
            .await
            .map_err(|_| no_subscription)
        }
    }
}

const SUBSCRIPTION_CLIS: [&str; 3] = ["cli:codex", "cli:claude", "cli:antigravity"];

/// Inherited connections prefer the selected subscription, then other signed-in
/// providers in the existing OpenAI-first order. Each candidate supplies its own model.
pub(crate) async fn resolve_available_subscription(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
) -> Result<ResolvedRuntimeProvider> {
    select_subscription(config, credentials, credentials_path, deps, false).await
}

async fn select_subscription(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
    allow_offline_bootstrap: bool,
) -> Result<ResolvedRuntimeProvider> {
    let saved = config
        .chat_model_choice
        .as_ref()
        .map(|choice| choice.profile_id.as_str());
    let eligible =
        |p: &ProviderProfile| p.auth_method == AuthMethod::OAuth && p.provider_kind.signs_in_only();
    let saved = saved.filter(|id| {
        SUBSCRIPTION_CLIS.contains(id) || config.profiles.iter().any(|p| p.id == *id && eligible(p))
    });
    let oauth = config.profiles.iter().filter(|p| eligible(p));
    let candidates = oauth
        .clone()
        .filter(|p| p.provider_kind == Provider::OpenAI)
        .chain(oauth.filter(|p| p.provider_kind == Provider::Anthropic))
        .map(|p| p.id.as_str())
        .chain(
            SUBSCRIPTION_CLIS
                .into_iter()
                .filter(|_| config.remote.mode == RemoteMode::Off),
        )
        .filter(|id| Some(*id) != saved);
    let mut bootstrap = None;
    for profile_id in saved.into_iter().chain(candidates) {
        match discover_profile(
            config,
            credentials,
            credentials_path,
            deps,
            profile_id,
            None,
            true,
        )
        .await
        {
            Ok(ProfileChoice::Available(choice)) => return Ok(choice),
            Ok(ProfileChoice::BootstrapOnly(choice)) => {
                if allow_offline_bootstrap && bootstrap.is_none() {
                    bootstrap = Some(choice);
                }
            }
            Err(error) => tracing::debug!(profile_id, %error, "subscription unavailable"),
        }
    }
    bootstrap.ok_or_else(|| AppError::Provider("Connect your ChatGPT or Claude subscription in Settings → Providers to enable chat on this server.".into()))
}

enum ProfileChoice {
    Available(ResolvedRuntimeProvider),
    /// A valid credential can start the foreground engine when its catalog is offline.
    /// Dreaming needs advertised models and rechecks the connection on its next pass.
    BootstrapOnly(ResolvedRuntimeProvider),
}

/// Resolve a bot's model on the same account. Gateways keep their explicit selection.
pub(crate) async fn resolve_available_profile(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
    profile_id: &str,
    preferred: Option<&str>,
    inherited_account: bool,
) -> Result<ResolvedRuntimeProvider> {
    match discover_profile(
        config,
        credentials,
        credentials_path,
        deps,
        profile_id,
        preferred,
        inherited_account,
    )
    .await?
    {
        ProfileChoice::Available(choice) => Ok(choice),
        ProfileChoice::BootstrapOnly(_) => Err(AppError::Provider(format!(
            "Model list unavailable for '{profile_id}'"
        ))),
    }
}

async fn discover_profile(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
    profile_id: &str,
    preferred: Option<&str>,
    inherited_account: bool,
) -> Result<ProfileChoice> {
    if rushdino_common::config::is_cli_profile_id(profile_id) {
        return crate::cli_providers::resolve_available_cli_model(
            config,
            deps.cli_providers,
            profile_id,
            preferred.or_else(|| config.chat_model_for(profile_id)),
            inherited_account,
        )
        .await
        .map(ProfileChoice::Available);
    }
    let (profile, catalog) = crate::provider_profiles::load_profile_catalog(config, profile_id)?;
    let listed = |id: &str| catalog.iter().any(|entry| entry.id == id);
    let preferred = preferred.map(str::trim).filter(|id| !id.is_empty());
    if profile.auth_method != AuthMethod::OAuth || !profile.provider_kind.signs_in_only() {
        return resolve_selected_provider_with_deps(
            config,
            credentials,
            credentials_path,
            deps,
            profile_id,
            preferred.or_else(|| config.chat_model_for(profile_id)),
        )
        .await
        .map(ProfileChoice::Available);
    }
    let canonical = match profile.provider_kind {
        Provider::OpenAI => DEFAULT_MAIN_MODEL,
        Provider::Anthropic => DEFAULT_ANTHROPIC_MODEL,
        _ => unreachable!(),
    };
    let bootstrap_model = preferred
        .filter(|id| listed(id) || profile.is_test_mock())
        .or_else(|| config.chat_model_for(profile_id).filter(|id| listed(id)))
        .or_else(|| listed(canonical).then_some(canonical))
        .or_else(|| catalog.first().map(|entry| entry.id.as_str()))
        .ok_or_else(|| AppError::Provider(format!("No available model for '{profile_id}'")))?;
    let mut resolved = resolve_profile(
        config,
        credentials,
        credentials_path,
        deps.token_sources,
        profile_id,
        Some(bootstrap_model),
    )
    .await?;
    let (token, model) = match &mut resolved.provider_config {
        ProviderConfig::OpenAI { auth, model, .. } => (auth.oauth_token().await?, model),
        ProviderConfig::Anthropic { auth, model, .. } => (auth.oauth_token().await?, model),
        _ => unreachable!(),
    };
    let local;
    let catalogs = match deps.token_sources {
        Some(cache) => &cache.model_lists,
        None => {
            local = SubscriptionModelsCache::default();
            &local
        }
    };
    match catalogs.models(&profile, &token).await? {
        SubscriptionModelsOutcome::Available(models) => {
            *model = preferred
                .into_iter()
                .chain(config.chat_model_for(profile_id))
                .chain((profile.provider_kind == Provider::OpenAI).then_some(DEFAULT_MAIN_MODEL))
                .find_map(|id| models.iter().find(|m| *m == id))
                .or_else(|| models.first())
                .ok_or_else(|| {
                    AppError::Provider(format!("No available model for '{profile_id}'"))
                })?
                .clone();
            Ok(ProfileChoice::Available(resolved))
        }
        SubscriptionModelsOutcome::Unsupported(_) | SubscriptionModelsOutcome::Offline => {
            Ok(ProfileChoice::BootstrapOnly(resolved))
        }
    }
}

#[cfg(test)]
pub async fn resolve_selected_provider(
    config: &AppConfig,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    resolve_selected_provider_with_deps(
        config,
        credentials,
        credentials_path,
        ProviderResolveDeps::default(),
        profile_id,
        model,
    )
    .await
}

pub(crate) async fn resolve_selected_provider_with_deps(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    deps: ProviderResolveDeps<'_>,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    if rushdino_common::config::is_cli_profile_id(profile_id) {
        return crate::cli_providers::resolve_cli_provider(
            config,
            deps.cli_providers,
            profile_id,
            model,
        )
        .await;
    }
    let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) else {
        return resolve_profile(
            config,
            credentials,
            credentials_path,
            deps.token_sources,
            profile_id,
            None,
        )
        .await;
    };
    let (profile, mut catalog) =
        crate::provider_profiles::load_profile_catalog(config, profile_id)?;
    let listed = |catalog: &[rushdino_providers::types::ModelInfo]| {
        catalog.iter().any(|entry| entry.id == model)
    };
    if !listed(&catalog) {
        let fallback_catalogs;
        let catalogs = match deps.catalogs {
            Some(catalogs) => catalogs,
            None => {
                fallback_catalogs = crate::gateway_catalog::GatewayCatalogs::new(config);
                &fallback_catalogs
            }
        };
        if let Some(fetched) = catalogs.models(&profile, false).await? {
            catalog = fetched.models;
        }
    }
    if !listed(&catalog) && !profile.is_test_mock() {
        return Err(AppError::Validation(format!(
            "Model '{model}' is unavailable for this provider"
        )));
    }
    resolve_profile(
        config,
        credentials,
        credentials_path,
        deps.token_sources,
        profile_id,
        Some(model),
    )
    .await
}

async fn resolve_profile(
    config: &AppConfig,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
    token_sources: Option<&TokenSourceCache>,
    profile_id: &str,
    model: Option<&str>,
) -> Result<ResolvedRuntimeProvider> {
    let profile = require_profile(config, profile_id)?;
    let model = match model {
        Some(model) => model,
        None => profile_model(config, profile)?,
    };
    let provider_config = provider_config_from_profile_with_cache(
        config,
        credentials,
        credentials_path,
        token_sources,
        profile,
        model,
    )
    .await?;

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
        .filter(|id| {
            profile.provider_kind != Provider::OpenAI
                || profile.is_test_mock()
                || rushdino_providers::catalog::is_choosable(&Provider::OpenAI, id)
        })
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

fn require_profile<'a>(config: &'a AppConfig, profile_id: &str) -> Result<&'a ProviderProfile> {
    config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| AppError::Provider(format!("provider '{}' does not exist", profile_id)))
}
