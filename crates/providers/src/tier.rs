//! Model tiers: how much capability a piece of work needs, resolved to a concrete model of the
//! provider profile that is active now. A tier never crosses providers.
//!
//! Ways this can go wrong, written before the code:
//! - an unknown tier is accepted, or a tier resolves to a model the profile's catalog lacks;
//! - a tier ordered by capability is not ordered by cost (fast dearer than deep);
//! - a local Ollama profile, whose models are not in the catalog, crashes or ignores the tier;
//! - a pinned model name that no catalog lists is accepted for a provider that has a catalog;
//! - the resolution is cached and stale after the profile changes;
//! - a cost claim invents dollars for a sign-in profile that is metered by quota;
//! - a sub-agent's tier resolves to a costlier model than the caller's own.
use serde::{Deserialize, Serialize};

use rushdino_common::config::{AuthMethod, Provider as ProviderKind};

use crate::catalog::get_static_models_for_auth;

/// Ordered by capability and cost: `Fast < Balanced < Deep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelTier {
    /// High-volume or simple work: the cheapest capable model.
    Fast,
    /// Ordinary work.
    Balanced,
    /// Deep reasoning or complex coding: the most capable model.
    Deep,
}

impl ModelTier {
    pub const ALL: [ModelTier; 3] = [ModelTier::Fast, ModelTier::Balanced, ModelTier::Deep];

    pub fn as_str(self) -> &'static str {
        match self {
            ModelTier::Fast => "fast",
            ModelTier::Balanced => "balanced",
            ModelTier::Deep => "deep",
        }
    }

    pub fn parse(value: &str) -> Option<ModelTier> {
        ModelTier::ALL
            .into_iter()
            .find(|tier| tier.as_str() == value.trim().to_ascii_lowercase())
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// What each tier is for, for tool descriptions that let an agent pick one.
pub const TIER_GUIDE: &str = "How much capability the work needs. fast: lookups, summaries, reformatting, classifying, filling a template, many repeated small steps, any step with a clear check (cheapest, about 1x). balanced: ordinary coding and edits, writing documents from sources, reviewing a patch, running a short Workflow (about 20x fast). deep: multi-phase plans, architecture, debugging with no known cause, work where a mistake is costly (about 80-100x fast). Choose the lowest tier that can do the work. A tier never runs a costlier model than the caller's own: one above it is lowered to the caller's tier. It resolves to a model of the active provider when the agent runs";

/// The model a tier stands for on one profile, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedModel {
    pub model: String,
    pub reason: String,
}

/// `[fast, balanced, deep]` for providers with a bundled tier catalog.
fn row(kind: &ProviderKind, auth: &AuthMethod) -> Option<[&'static str; 3]> {
    match (kind, auth) {
        (ProviderKind::OpenAI, AuthMethod::OAuth) => {
            Some(["gpt-6-luna", "gpt-6-sol", "gpt-6-astra"])
        }
        (ProviderKind::OpenAI, _) => Some(["gpt-6-luna", "gpt-6-sol", "gpt-6-astra"]),
        (ProviderKind::Anthropic, _) => Some([
            "claude-haiku-4-5-20251001",
            "claude-sonnet-5",
            "claude-fable-5-1",
        ]),
        (ProviderKind::Ollama, _) => None,
        (ProviderKind::OpenRouter, _) => None,
        (ProviderKind::OpenCode, _) => None,
        (ProviderKind::Vercel, _) => None,
    }
}

pub fn resolve_tier(
    kind: &ProviderKind,
    auth: &AuthMethod,
    tier: ModelTier,
    default_model: &str,
) -> ResolvedModel {
    let Some(models) = row(kind, auth) else {
        return ResolvedModel {
            model: default_model.to_owned(),
            reason: "this provider uses the profile's default model for every tier".to_owned(),
        };
    };
    let id = models[tier.index()];
    if get_static_models_for_auth(kind.clone(), auth)
        .iter()
        .any(|m| m.id == id)
    {
        ResolvedModel {
            model: id.to_owned(),
            reason: format!("the {} tier of this provider", tier.as_str()),
        }
    } else {
        ResolvedModel {
            model: default_model.to_owned(),
            reason: format!("the catalog no longer lists {id}, so the profile's own model is used"),
        }
    }
}

/// The tier `model` stands for on its provider, or `None` when the provider's row does not list it.
pub fn tier_of(kind: &ProviderKind, auth: &AuthMethod, model: &str) -> Option<ModelTier> {
    let index = row(kind, auth)?.iter().position(|id| *id == model.trim())?;
    Some(ModelTier::ALL[index])
}

/// `tier`, lowered to the tier of `ceiling`, the model of the agent asking, so work it hands on
/// never runs a costlier model than its own. A ceiling no tier row lists caps nothing.
pub fn cap_tier(
    kind: &ProviderKind,
    auth: &AuthMethod,
    tier: ModelTier,
    ceiling: &str,
) -> ModelTier {
    match tier_of(kind, auth, ceiling) {
        Some(cap) => tier.min(cap),
        None => tier,
    }
}

/// Bundled providers validate pinned names against their catalog.
pub fn check_pinned_model(
    kind: &ProviderKind,
    auth: &AuthMethod,
    model: &str,
) -> Result<(), String> {
    if model.trim().is_empty() || model.contains(['\n', '\r']) {
        return Err("a model name is one non-empty line".to_owned());
    }
    if matches!(
        kind,
        ProviderKind::Ollama | ProviderKind::OpenRouter | ProviderKind::Vercel
    ) {
        return Ok(());
    }
    let models = get_static_models_for_auth(kind.clone(), auth);
    if models.iter().any(|m| m.id == model.trim()) {
        Ok(())
    } else {
        let mut known: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        known.truncate(12);
        Err(format!(
            "{model:?} is not a model of the active provider; known models include {}. To choose by capability instead of by name, set a model tier (fast, balanced or deep)",
            known.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tier_never_rises_above_the_callers_model() {
        let (kind, auth) = (ProviderKind::OpenAI, AuthMethod::ApiKey);
        assert_eq!(
            tier_of(&kind, &auth, "gpt-6-sol"),
            Some(ModelTier::Balanced)
        );
        assert_eq!(tier_of(&kind, &auth, "gpt-4.1"), None);
        for (tier, ceiling, capped) in [
            (ModelTier::Deep, "gpt-6-luna", ModelTier::Fast),
            (ModelTier::Deep, "gpt-6-sol", ModelTier::Balanced),
            (ModelTier::Fast, "gpt-6-astra", ModelTier::Fast),
            (ModelTier::Balanced, "gpt-6-astra", ModelTier::Balanced),
            (ModelTier::Deep, "gpt-4.1", ModelTier::Deep),
        ] {
            assert_eq!(
                cap_tier(&kind, &auth, tier, ceiling),
                capped,
                "{tier:?} under {ceiling}"
            );
        }
    }
}
