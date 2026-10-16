//! The provider and model of runs that name none: Main chat's saved picker choice, else the
//! profile of the last desktop chat request that named one, else the first profile that resolves.
use std::{path::PathBuf, sync::Arc};

use arc_swap::ArcSwap;
use rushdino_agent::background_model::{
    BackgroundChoice, BackgroundProvider, BackgroundProviderSource,
};
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppConfig, CredentialsConfig, Result};
use rushdino_providers::ProviderService;
use sqlx::SqlitePool;

use crate::provider_runtime::{
    provider_kind_label, resolve_first_provider, resolve_selected_provider, ResolvedRuntimeProvider,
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
    let picked = config
        .chat_model_choice
        .as_ref()
        .map(|choice| choice.profile_id.clone());
    let last = last_chat_profile(pool).await;
    for profile_id in picked.into_iter().chain(last) {
        match resolve_selected_provider(
            config,
            &mut credentials,
            credentials_path,
            &profile_id,
            config.chat_model_for(&profile_id),
        )
        .await
        {
            Ok(resolved) => return Ok(resolved),
            Err(error) => {
                tracing::info!(%profile_id, %error, "chat profile unavailable; trying the next")
            }
        }
    }
    resolve_first_provider(config, &mut credentials, credentials_path).await
}

async fn last_chat_profile(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar(
        "SELECT fallback_profile_id FROM runtime_runs \
         WHERE conversation_id = ? AND fallback_profile_id IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(DESKTOP_CONVERSATION_ID)
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        tracing::warn!(%error, "last chat profile lookup failed");
        None
    })
}
