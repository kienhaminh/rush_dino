//! The provider and model used by runs that do not specify one.
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwap;
use rushdino_agent::background_model::{
    BackgroundChoice, BackgroundProvider, BackgroundProviderSource,
};
use rushdino_common::Result;
use rushdino_providers::ProviderService;
use rushdino_security::SecretRedactor;

use crate::{
    cli_providers::CliProvidersCache,
    config_store::ConfigStore,
    gateway_catalog::GatewayCatalogs,
    provider_runtime::{
        provider_kind_label, resolve_default_provider_with_deps,
        resolve_selected_provider_with_deps, ProviderResolveDeps, ResolvedRuntimeProvider,
        TokenSourceCache,
    },
    runtime_state::{update_redactor_secrets_if_changed, RuntimeSnapshot},
};

#[derive(Clone)]
pub(crate) struct BackgroundChoices {
    pub(crate) snapshot: Arc<ArcSwap<RuntimeSnapshot>>,
    pub(crate) config_store: Arc<ConfigStore>,
    pub(crate) catalogs: Arc<GatewayCatalogs>,
    pub(crate) cli_providers: Arc<CliProvidersCache>,
    pub(crate) token_sources: Arc<TokenSourceCache>,
    pub(crate) redactor: Arc<SecretRedactor>,
    pub(crate) redactor_secrets: Arc<Mutex<Option<Vec<String>>>>,
}

impl BackgroundChoices {
    pub(crate) async fn resolve(&self) -> Result<ResolvedRuntimeProvider> {
        let credentials = self.config_store.load_credentials_with_env_cached()?;
        let resolved = resolve_default_provider_with_deps(
            &self.snapshot.load().config,
            credentials.as_ref(),
            self.config_store.credentials_path(),
            ProviderResolveDeps {
                catalogs: Some(&self.catalogs),
                cli_providers: Some(&self.cli_providers),
                token_sources: Some(&self.token_sources),
            },
        )
        .await?;
        update_redactor_secrets_if_changed(
            &self.redactor,
            &self.redactor_secrets,
            credentials.secret_values(),
        );
        Ok(resolved)
    }
}

#[async_trait::async_trait]
impl BackgroundProviderSource for BackgroundChoices {
    async fn resolve(&self) -> Result<BackgroundProvider> {
        let resolved = BackgroundChoices::resolve(self).await?;
        Ok(BackgroundProvider {
            provider: Arc::new(ProviderService::from_config(&resolved.provider_config)?),
            provider_name: provider_kind_label(&resolved.provider_kind).to_owned(),
            profile_id: resolved.profile_id,
        })
    }

    async fn resolve_pinned(&self, profile_id: &str, model: &str) -> Result<BackgroundChoice> {
        let credentials_path = self.config_store.credentials_path();
        let credentials = self.config_store.load_credentials_with_env_cached()?;
        let resolved = resolve_selected_provider_with_deps(
            &self.snapshot.load().config,
            credentials.as_ref(),
            credentials_path,
            ProviderResolveDeps {
                catalogs: Some(&self.catalogs),
                cli_providers: Some(&self.cli_providers),
                token_sources: Some(&self.token_sources),
            },
            profile_id,
            Some(model),
        )
        .await?;
        update_redactor_secrets_if_changed(
            &self.redactor,
            &self.redactor_secrets,
            credentials.secret_values(),
        );
        Ok(BackgroundChoice {
            provider: Arc::new(ProviderService::from_config(&resolved.provider_config)?),
            provider_name: provider_kind_label(&resolved.provider_kind).to_owned(),
            profile_id: Some(resolved.profile_id),
            model: model.to_owned(),
        })
    }

    async fn resolve_dream(
        &self,
        profile_id: Option<&str>,
        preferred_model: Option<&str>,
    ) -> Result<BackgroundChoice> {
        let credentials = self.config_store.load_credentials_with_env_cached()?;
        let config = &self.snapshot.load_full().config;
        let path = self.config_store.credentials_path();
        let deps = ProviderResolveDeps {
            catalogs: Some(&self.catalogs),
            cli_providers: Some(&self.cli_providers),
            token_sources: Some(&self.token_sources),
        };
        let resolved = if let Some(id) = profile_id {
            crate::provider_runtime::resolve_available_profile(
                config,
                &credentials,
                path,
                deps,
                id,
                preferred_model,
                false,
            )
            .await?
        } else {
            crate::provider_runtime::resolve_available_subscription(
                config,
                &credentials,
                path,
                deps,
            )
            .await?
        };
        update_redactor_secrets_if_changed(
            &self.redactor,
            &self.redactor_secrets,
            credentials.secret_values(),
        );
        let provider = Arc::new(ProviderService::from_config(&resolved.provider_config)?);
        Ok(BackgroundChoice {
            model: provider.model().to_owned(),
            provider,
            provider_name: provider_kind_label(&resolved.provider_kind).to_owned(),
            profile_id: Some(resolved.profile_id),
        })
    }
}
