//! Unattended runs use the harness default unless an agent names a model or tier.
use std::sync::Arc;

use rushdino_common::Result;
use rushdino_providers::Provider;

use crate::agent_manager::AgentTemplate;

pub struct BackgroundProvider {
    pub provider: Arc<Provider>,
    pub provider_name: String,
    pub profile_id: String,
}

#[async_trait::async_trait]
pub trait BackgroundProviderSource: Send + Sync {
    async fn resolve(&self) -> Result<BackgroundProvider>;

    async fn resolve_pinned(&self, _profile_id: &str, _model: &str) -> Result<BackgroundChoice> {
        Err(rushdino_common::AppError::Provider(
            "pinned profile resolution unavailable".into(),
        ))
    }
}

pub struct BackgroundChoice {
    pub provider: Arc<Provider>,
    pub provider_name: String,
    pub profile_id: Option<String>,
    pub model: String,
}

impl BackgroundChoice {
    pub fn trace_identity(&self) -> crate::tracing::ModelIdentity {
        trace_identity(&self.provider, &self.provider_name, &self.model)
    }
}

fn trace_identity(provider: &Provider, name: &str, model: &str) -> crate::tracing::ModelIdentity {
    use rushdino_common::config::AuthMethod;
    crate::tracing::ModelIdentity {
        provider: name.to_owned(),
        model: model.to_owned(),
        auth_method: match provider.kind_and_auth().1 {
            AuthMethod::ApiKey => "apikey",
            AuthMethod::OAuth => "oauth",
            AuthMethod::Cli => "cli",
        }
        .to_owned(),
    }
}

#[derive(Clone)]
pub struct BackgroundModels {
    source: Option<Arc<dyn BackgroundProviderSource>>,
    fallback: Arc<Provider>,
    fallback_name: String,
}

impl BackgroundModels {
    pub(crate) fn new(
        source: Option<Arc<dyn BackgroundProviderSource>>,
        fallback: Arc<Provider>,
        fallback_name: String,
    ) -> Self {
        Self {
            source,
            fallback,
            fallback_name,
        }
    }

    async fn provider(&self) -> (Arc<Provider>, String, Option<String>) {
        if let Some(source) = &self.source {
            match source.resolve().await {
                Ok(resolved) => {
                    return (
                        resolved.provider,
                        resolved.provider_name,
                        Some(resolved.profile_id),
                    )
                }
                Err(error) => {
                    tracing::warn!(%error, "background provider unavailable; using the engine's")
                }
            }
        }
        (self.fallback.clone(), self.fallback_name.clone(), None)
    }

    pub(crate) async fn selected_profile(&self) -> Result<BackgroundProvider> {
        match &self.source {
            Some(source) => source.resolve().await,
            None => Err(rushdino_common::AppError::Provider(
                "provider profile resolution unavailable".into(),
            )),
        }
    }

    pub(crate) async fn assignment_pinned(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<BackgroundChoice> {
        match &self.source {
            Some(source) => source.resolve_pinned(profile_id, model).await,
            None => Err(rushdino_common::AppError::Provider(
                "pinned profile resolution unavailable".into(),
            )),
        }
    }

    /// The harness default provider and model.
    pub(crate) async fn runtime(&self) -> BackgroundChoice {
        let (provider, provider_name, profile_id) = self.provider().await;
        BackgroundChoice {
            model: provider.model().to_owned(),
            provider,
            provider_name,
            profile_id,
        }
    }

    pub(crate) async fn choose(&self, template: &AgentTemplate) -> BackgroundChoice {
        if let (Some(pid), Some(model)) = (
            template
                .profile_id
                .as_deref()
                .filter(|s| !s.trim().is_empty()),
            template.model.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            if let Ok(choice) = self.assignment_pinned(pid, model).await {
                return choice;
            }
        }
        let (provider, provider_name, profile_id) = self.provider().await;
        let chosen = crate::model_choice::resolve_agent_model(template, &provider);
        BackgroundChoice {
            provider,
            provider_name,
            profile_id,
            model: chosen.model,
        }
    }
}
