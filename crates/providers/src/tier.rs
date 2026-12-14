//! Model tiers: how much capability a piece of work needs, resolved to a concrete model of the
//! provider profile that is active now. A tier never crosses providers.
//!
//! Ways this can go wrong, written before the code:
//! - an unknown tier is accepted, or a tier resolves to a model the profile's catalog lacks;
//! - a tier ordered by capability is not ordered by cost (fast dearer than deep);
//! - a profile whose models are not in a bundled catalog crashes or ignores the tier;
//! - the resolution is cached and stale after the profile changes;
//! - a cost claim invents dollars for a sign-in profile that is metered by quota;
//! - a sub-agent's tier resolves to a costlier model than the caller's own.
use serde::{Deserialize, Serialize};

use rushdino_common::config::{AuthMethod, Provider as ProviderKind};

use crate::catalog::get_static_models;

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

/// The model a tier stands for on one profile, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedModel {
    pub model: String,
    pub reason: String,
}

/// `[fast, balanced, deep]` for providers with a bundled tier catalog.
/// All OpenAI tiers use the flagship default and all Anthropic tiers use `claude-opus-5-5`
/// so bots never drop to smaller legacy models.
fn row(kind: &ProviderKind, auth: &AuthMethod) -> Option<[&'static str; 3]> {
    match (kind, auth) {
        (ProviderKind::OpenAI, _) => Some([crate::catalog::DEFAULT_MAIN_MODEL; 3]),
        (ProviderKind::Anthropic, _) => {
            Some(["claude-opus-5-5", "claude-opus-5-5", "claude-opus-5-5"])
        }
        (ProviderKind::OpenRouter, _) => None,
        (ProviderKind::OpenCode, _) => None,
        (ProviderKind::Vercel, _) => None,
        (ProviderKind::Antigravity, _) => None,
    }
}

pub fn resolve_tier(
    kind: &ProviderKind,
    auth: &AuthMethod,
    tier: ModelTier,
    model: &str,
) -> ResolvedModel {
    let Some(models) = row(kind, auth) else {
        return ResolvedModel {
            model: model.to_owned(),
            reason: "this provider runs its chosen model for every tier".to_owned(),
        };
    };
    // A saved choice or live account fallback may be the only available OpenAI model.
    if *kind == ProviderKind::OpenAI && crate::catalog::is_choosable(kind, model) {
        return ResolvedModel {
            model: model.trim().to_owned(),
            reason: "OpenAI tiers follow the active curated model".to_owned(),
        };
    }
    let id = models[tier.index()];
    if get_static_models(kind.clone()).iter().any(|m| m.id == id) {
        ResolvedModel {
            model: id.to_owned(),
            reason: format!("the {} tier of this provider", tier.as_str()),
        }
    } else {
        ResolvedModel {
            model: model.to_owned(),
            reason: format!("the catalog no longer lists {id}, so the chosen model is used"),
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

#[cfg(test)]
#[path = "tier_tests.rs"]
mod tests;
