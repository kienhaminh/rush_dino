//! Which model an agent's turn runs on: a pinned name, else its capability tier resolved on the
//! active provider profile, else the profile's default. Resolution reads the provider it is given
//! each time, so a profile change is picked up by the next turn.
use rushdino_providers::{types::ThinkingLevel, ModelTier, Provider};
use serde::Serialize;

use crate::agent_manager::AgentTemplate;

tokio::task_local! {
    static TURN_PROVIDER: std::sync::Arc<Provider>;
    static TURN_THINKING_LEVEL: ThinkingLevel;
}

pub(crate) async fn with_provider<F: std::future::Future>(
    provider: Option<std::sync::Arc<Provider>>,
    future: F,
) -> F::Output {
    match provider {
        Some(provider) => TURN_PROVIDER.scope(provider, future).await,
        None => future.await,
    }
}

pub(crate) fn current_provider() -> Option<std::sync::Arc<Provider>> {
    TURN_PROVIDER.try_with(Clone::clone).ok()
}

pub(crate) async fn with_thinking_level<F: std::future::Future>(
    level: ThinkingLevel,
    future: F,
) -> F::Output {
    TURN_THINKING_LEVEL.scope(level, future).await
}

pub(crate) fn current_thinking_level() -> Option<ThinkingLevel> {
    TURN_THINKING_LEVEL.try_with(Clone::clone).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentModel {
    pub model: String,
    /// `pinned`, `tier` or `default`.
    pub source: &'static str,
    pub reason: String,
}

pub fn resolve_agent_model(template: &AgentTemplate, provider: &Provider) -> AgentModel {
    if let Some(pinned) = template.model.as_deref().filter(|m| !m.trim().is_empty()) {
        return AgentModel {
            model: pinned.trim().to_owned(),
            source: "pinned",
            reason: "pinned by name".to_owned(),
        };
    }
    if let Some(tier) = template.model_tier.as_deref().and_then(ModelTier::parse) {
        let resolved = provider.resolve_tier(tier);
        return AgentModel {
            model: resolved.model,
            source: "tier",
            reason: resolved.reason,
        };
    }
    AgentModel {
        model: provider.model().to_owned(),
        source: "default",
        reason: "no tier or pinned model, so the profile's default model".to_owned(),
    }
}

/// The override to put on an agent's config, or `None` to leave the profile's default in place.
pub fn model_override(template: &AgentTemplate, provider: &Provider) -> Option<String> {
    let chosen = resolve_agent_model(template, provider);
    (chosen.source != "default").then_some(chosen.model)
}
