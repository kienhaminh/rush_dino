//! Which model an agent's turn runs on: a pinned name, else its capability tier resolved on the
//! active provider profile, else the profile's default. Resolution reads the provider it is given
//! each time, so a profile change is picked up by the next turn.
use rushdino_providers::{ModelTier, Provider};
use serde::Serialize;

use crate::agent_manager::AgentTemplate;

tokio::task_local! {
    static TURN_PROVIDER: std::sync::Arc<Provider>;
}

pub(crate) fn with_provider<F: std::future::Future>(
    provider: Option<std::sync::Arc<Provider>>,
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    match provider {
        Some(provider) => futures::future::Either::Left(TURN_PROVIDER.scope(provider, future)),
        None => futures::future::Either::Right(future),
    }
}

pub(crate) fn current_provider() -> Option<std::sync::Arc<Provider>> {
    TURN_PROVIDER.try_with(Clone::clone).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentModel {
    pub model: String,
    /// `pinned`, `tier` or `default`.
    pub source: &'static str,
    pub reason: String,
}

/// The caller is the chat model: an agent's model never ranks above it.
pub fn resolve_agent_model(template: &AgentTemplate, provider: &Provider) -> AgentModel {
    let ceiling = provider.model();
    if let Some(pinned) = template.model.as_deref().filter(|m| !m.trim().is_empty()) {
        let pinned = pinned.trim();
        if pinned == rushdino_providers::catalog::DEFAULT_MAIN_MODEL
            && provider.kind_and_auth().0 == rushdino_common::config::Provider::Anthropic
        {
            return AgentModel {
                model: rushdino_providers::catalog::DEFAULT_ANTHROPIC_MODEL.to_owned(),
                source: "default",
                reason: "default bot model mapped to Anthropic flagship".to_owned(),
            };
        }
        if let Some(tier) = provider.tier_of(pinned) {
            let capped = provider.cap_tier(tier, ceiling);
            if capped < tier {
                return AgentModel {
                    model: provider.resolve_tier(capped).model,
                    source: "tier",
                    reason: format!(
                        "{pinned} ranks above the caller's {ceiling}, so the {} tier",
                        capped.as_str()
                    ),
                };
            }
        }
        return AgentModel {
            model: pinned.to_owned(),
            source: "pinned",
            reason: "pinned by name".to_owned(),
        };
    }
    if let Some(tier) = template.model_tier.as_deref().and_then(ModelTier::parse) {
        let capped = provider.cap_tier(tier, ceiling);
        let resolved = provider.resolve_tier(capped);
        let reason = if capped < tier {
            format!("{} capped at the caller's {ceiling}", tier.as_str())
        } else {
            resolved.reason
        };
        return AgentModel {
            model: resolved.model,
            source: "tier",
            reason,
        };
    }
    AgentModel {
        model: provider.model().to_owned(),
        source: "default",
        reason: "no tier or pinned model, so the chat model".to_owned(),
    }
}

/// The model saved on a new bot that names no model or tier: the connected provider's default.
pub fn default_bot_model(provider: &Provider) -> &'static str {
    match provider.kind_and_auth().0 {
        rushdino_common::config::Provider::Anthropic => {
            rushdino_providers::catalog::DEFAULT_ANTHROPIC_MODEL
        }
        _ => rushdino_providers::catalog::DEFAULT_MAIN_MODEL,
    }
}

/// Whether `template` is pinned to both a provider profile and a model.
pub fn has_pinned_model(template: &AgentTemplate) -> bool {
    let set = |value: &Option<String>| value.as_deref().is_some_and(|s| !s.trim().is_empty());
    set(&template.profile_id) && set(&template.model)
}

/// The override to put on an agent's config, or `None` to leave the profile's default in place.
pub fn model_override(template: &AgentTemplate, provider: &Provider) -> Option<String> {
    let chosen = resolve_agent_model(template, provider);
    (chosen.source != "default").then_some(chosen.model)
}

/// Resolve a tier selected for this delegation on the active provider.
pub fn resolve_delegation_model(provider: &Provider, tier: ModelTier) -> AgentModel {
    let resolved = provider.resolve_tier(tier);
    AgentModel {
        model: resolved.model,
        source: "delegation",
        reason: format!("Main selected {}: {}", tier.as_str(), resolved.reason),
    }
}

#[cfg(test)]
#[path = "model_choice_tests.rs"]
mod tests;
