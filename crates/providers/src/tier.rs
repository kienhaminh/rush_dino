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

/// The model a tier stands for on one profile, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedModel {
    pub model: String,
    pub reason: String,
}

/// `[fast, balanced, deep]` for providers with a bundled tier catalog.
/// All OpenAI tiers stay at `gpt-6.2-sol` and all Anthropic tiers use `claude-opus-5-5`
/// so bots never drop to smaller legacy models.
fn row(kind: &ProviderKind, auth: &AuthMethod) -> Option<[&'static str; 3]> {
    match (kind, auth) {
        (ProviderKind::OpenAI, AuthMethod::OAuth) => {
            Some(["gpt-6.2-sol", "gpt-6.2-sol", "gpt-6.2-sol"])
        }
        (ProviderKind::OpenAI, _) => Some(["gpt-6.2-sol", "gpt-6.2-sol", "gpt-6.2-sol"]),
        (ProviderKind::Anthropic, _) => {
            Some(["claude-opus-5-5", "claude-opus-5-5", "claude-opus-5-5"])
        }
        (ProviderKind::OpenRouter, _) => None,
        (ProviderKind::OpenCode, _) => None,
        (ProviderKind::Vercel, _) => None,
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
mod tests {
    use super::*;

    #[test]
    fn all_tiers_stay_at_or_above_configured_floor() {
        for (kind, expected) in [
            (ProviderKind::OpenAI, "gpt-6.2-sol"),
            (ProviderKind::Anthropic, "claude-opus-5-5"),
        ] {
            for auth in [AuthMethod::ApiKey, AuthMethod::OAuth] {
                for tier in ModelTier::ALL {
                    let resolved = resolve_tier(&kind, &auth, tier, "fallback-model");
                    assert_eq!(resolved.model, expected, "{kind:?} {auth:?} {tier:?}");
                }
                assert!(tier_of(&kind, &auth, expected).is_some());
                assert_eq!(tier_of(&kind, &auth, "gpt-4.1"), None);
                assert_eq!(
                    cap_tier(&kind, &auth, ModelTier::Deep, expected),
                    ModelTier::Fast
                );
                assert_eq!(
                    cap_tier(&kind, &auth, ModelTier::Deep, "gpt-4.1"),
                    ModelTier::Deep
                );
            }
        }
    }
}
