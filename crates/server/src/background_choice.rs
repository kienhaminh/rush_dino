//! The provider and model used by runs that do not specify one.
use std::sync::Arc;

use arc_swap::ArcSwap;
use rushdino_agent::background_model::{
    BackgroundChoice, BackgroundProvider, BackgroundProviderSource,
};
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_providers::ProviderService;
use rushdino_security::SecretRedactor;

use crate::{
    config_store::ConfigStore,
    gateway_catalog::GatewayCatalogs,
    provider_runtime::{
        provider_kind_label, resolve_default_provider, resolve_selected_provider_with_catalogs,
        ResolvedRuntimeProvider,
    },
    runtime_state::{update_redactor_secrets, RuntimeSnapshot},
};

#[derive(Clone)]
pub(crate) struct BackgroundChoices {
    pub(crate) snapshot: Arc<ArcSwap<RuntimeSnapshot>>,
    pub(crate) config_store: Arc<ConfigStore>,
    pub(crate) catalogs: Arc<GatewayCatalogs>,
    pub(crate) redactor: Arc<SecretRedactor>,
}

impl BackgroundChoices {
    pub(crate) async fn resolve(&self) -> Result<ResolvedRuntimeProvider> {
        let mut credentials = self.config_store.load_credentials_with_env()?;
        let resolved = resolve_default_provider(
            &self.snapshot.load().config,
            &mut credentials,
            self.config_store.credentials_path(),
        )
        .await?;
        update_redactor_secrets(&self.redactor, &credentials);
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
        let mut credentials =
            CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
        let resolved = resolve_selected_provider_with_catalogs(
            &self.snapshot.load().config,
            &mut credentials,
            credentials_path,
            Some(&self.catalogs),
            profile_id,
            Some(model),
        )
        .await?;
        update_redactor_secrets(&self.redactor, &credentials);
        Ok(BackgroundChoice {
            provider: Arc::new(ProviderService::from_config(&resolved.provider_config)?),
            provider_name: provider_kind_label(&resolved.provider_kind).to_owned(),
            profile_id: Some(resolved.profile_id),
            model: model.to_owned(),
        })
    }
}

pub(crate) async fn resolve(
    config: &AppConfig,
    credentials_path: &std::path::Path,
) -> Result<ResolvedRuntimeProvider> {
    let mut credentials = CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
    resolve_default_provider(config, &mut credentials, credentials_path).await
}
