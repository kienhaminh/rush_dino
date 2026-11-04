//! The provider and model used by runs that do not specify one.
use std::{path::PathBuf, sync::Arc};

use arc_swap::ArcSwap;
use rushdino_agent::background_model::{
    BackgroundChoice, BackgroundProvider, BackgroundProviderSource,
};
use rushdino_common::{AppConfig, CredentialsConfig, Result};
use rushdino_providers::ProviderService;
use sqlx::SqlitePool;

use crate::provider_runtime::{
    provider_kind_label, resolve_default_provider, resolve_selected_provider,
    ResolvedRuntimeProvider,
};

#[derive(Clone)]
pub(crate) struct BackgroundChoices {
    pub(crate) config: Arc<ArcSwap<AppConfig>>,
    pub(crate) credentials_path: PathBuf,
    pub(crate) pool: Arc<SqlitePool>,
}

impl BackgroundChoices {
    pub(crate) async fn resolve(&self) -> Result<ResolvedRuntimeProvider> {
        resolve(&self.config.load(), &self.credentials_path, &self.pool).await
    }

    /// The provider of a Workflow pinned to `profile_id` and `model` when it was created.
    pub(crate) async fn resolve_pinned(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<BackgroundChoice> {
        let mut credentials =
            CredentialsConfig::load_from_path(&self.credentials_path)?.with_env_fallbacks();
        let resolved = resolve_selected_provider(
            &self.config.load(),
            &mut credentials,
            &self.credentials_path,
            profile_id,
            Some(model),
        )
        .await?;
        Ok(BackgroundChoice {
            provider: Arc::new(ProviderService::from_config(&resolved.provider_config)?),
            provider_name: provider_kind_label(&resolved.provider_kind).to_owned(),
            profile_id: Some(resolved.profile_id),
            model: model.to_owned(),
            effort: None,
        })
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
        BackgroundChoices::resolve_pinned(self, profile_id, model).await
    }
}

pub(crate) async fn resolve(
    config: &AppConfig,
    credentials_path: &std::path::Path,
    pool: &SqlitePool,
) -> Result<ResolvedRuntimeProvider> {
    let mut credentials = CredentialsConfig::load_from_path(credentials_path)?.with_env_fallbacks();
    let _ = pool;
    resolve_default_provider(config, &mut credentials, credentials_path).await
}
