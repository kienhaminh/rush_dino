//! The provider, model and effort of an unattended run. The server names the provider (the last
//! desktop chat pick, else the first profile that resolves); an agent's pinned model or tier
//! wins, otherwise Jev picks the tier and effort within that provider.
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};

use rushdino_common::{jev::JevClient, Result};
use rushdino_providers::{types::ThinkingLevel, ModelTier, Provider};

use crate::agent_manager::AgentTemplate;

const ROUTE_MEMO_LIMIT: usize = 512;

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
    pub effort: Option<ThinkingLevel>,
}

impl BackgroundProvider {
    pub fn trace_identity(&self) -> crate::tracing::ModelIdentity {
        trace_identity(&self.provider, &self.provider_name, self.provider.model())
    }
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
            AuthMethod::None => "none",
        }
        .to_owned(),
    }
}

#[derive(Clone)]
pub struct BackgroundModels {
    source: Option<Arc<dyn BackgroundProviderSource>>,
    fallback: Arc<Provider>,
    fallback_name: String,
    jev: Option<Arc<JevClient>>,
    /// Whether runs that name no model ask Jev; in manual mode they keep the chat model.
    auto: bool,
    routes: Arc<Mutex<HashMap<u64, (ModelTier, ThinkingLevel)>>>,
}

impl BackgroundModels {
    pub(crate) fn new(
        source: Option<Arc<dyn BackgroundProviderSource>>,
        fallback: Arc<Provider>,
        fallback_name: String,
        jev: Option<Arc<JevClient>>,
        auto: bool,
    ) -> Self {
        Self {
            source,
            fallback,
            fallback_name,
            jev,
            auto,
            routes: Arc::default(),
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

    /// The background provider's own model, without Jev routing.
    pub(crate) async fn runtime(&self) -> BackgroundChoice {
        let (provider, provider_name, profile_id) = self.provider().await;
        BackgroundChoice {
            model: provider.model().to_owned(),
            provider,
            provider_name,
            profile_id,
            effort: None,
        }
    }

    pub(crate) async fn choose(
        &self,
        input: &str,
        template: Option<&AgentTemplate>,
    ) -> BackgroundChoice {
        let (provider, provider_name, profile_id) = self.provider().await;
        if let Some(chosen) = template
            .map(|template| crate::model_choice::resolve_agent_model(template, &provider))
            .filter(|chosen| chosen.source != "default")
        {
            return BackgroundChoice {
                provider,
                provider_name,
                profile_id,
                model: chosen.model,
                effort: None,
            };
        }
        let routed = if self.auto {
            self.route(input).await
        } else {
            None
        };
        let (model, effort) = match routed {
            Some((tier, effort)) => {
                let tier = provider.cap_tier(tier, provider.model());
                (provider.resolve_tier(tier).model, Some(effort))
            }
            None => (provider.model().to_owned(), None),
        };
        BackgroundChoice {
            provider,
            provider_name,
            profile_id,
            model,
            effort,
        }
    }

    pub(crate) async fn project_overrides(
        &self,
        selection: rushdino_common::config::ModelSelection,
    ) -> Result<crate::engine::AssistantRunOverrides> {
        let resolved = match &self.source {
            Some(source) => Some(source.resolve().await?),
            None => None,
        };
        let provider = resolved
            .as_ref()
            .map(|choice| choice.provider.clone())
            .unwrap_or_else(|| self.fallback.clone());
        Ok(crate::engine::AssistantRunOverrides {
            model_selection: Some(selection),
            model: Some(provider.model().to_owned()),
            provider: Some(provider),
            provider_name: Some(
                resolved
                    .as_ref()
                    .map(|choice| choice.provider_name.clone())
                    .unwrap_or_else(|| self.fallback_name.clone()),
            ),
            profile_id: resolved.map(|choice| choice.profile_id),
            ..Default::default()
        })
    }

    pub(crate) async fn choose_pinned(
        &self,
        profile_id: &str,
        model: &str,
    ) -> Result<BackgroundChoice> {
        if let Some(source) = &self.source {
            return source.resolve_pinned(profile_id, model).await;
        }
        Ok(BackgroundChoice {
            provider: self.fallback.clone(),
            provider_name: self.fallback_name.clone(),
            profile_id: None,
            model: model.to_owned(),
            effort: None,
        })
    }

    /// Jev's tier and effort for `input`; a text it already answered is not asked again.
    pub(crate) async fn route(&self, input: &str) -> Option<(ModelTier, ThinkingLevel)> {
        let jev = self.jev.as_ref()?;
        let query: String = input.chars().take(4000).collect();
        let key = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            query.hash(&mut hasher);
            hasher.finish()
        };
        if let Some(route) = self.routes.lock().ok()?.get(&key).cloned() {
            return Some(route);
        }
        let decision = match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            jev.route_model_effort(&query),
        )
        .await
        {
            Ok(Ok(decision)) => decision,
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "Jev model/effort routing failed; using default model");
                return None;
            }
            Err(_) => {
                tracing::warn!("Jev model/effort routing timed out; using default model");
                return None;
            }
        };
        let (Some(tier), Some(effort)) = (
            ModelTier::parse(&decision.tier),
            ThinkingLevel::parse(&decision.effort),
        ) else {
            tracing::warn!(
                ?decision,
                "Jev routed to an unknown tier or effort; using default model"
            );
            return None;
        };
        if let Ok(mut routes) = self.routes.lock() {
            if routes.len() >= ROUTE_MEMO_LIMIT {
                routes.clear();
            }
            routes.insert(key, (tier, effort.clone()));
        }
        Some((tier, effort))
    }
}
