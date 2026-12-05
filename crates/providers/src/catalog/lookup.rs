use crate::types::ModelInfo;
use rushdino_common::config::Provider;

use super::{anthropic::anthropic_models, openai::openai_models};

type ContextWindowResolver = dyn Fn(&str) -> Option<u32> + Send + Sync;

/// Resolves a model's live context window (in tokens) from synced gateway catalogs.
#[derive(Clone)]
pub struct ContextWindowLookup(std::sync::Arc<ContextWindowResolver>);

impl std::fmt::Debug for ContextWindowLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ContextWindowLookup(<fn>)")
    }
}

impl ContextWindowLookup {
    pub fn new<F>(resolver: F) -> Self
    where
        F: Fn(&str) -> Option<u32> + Send + Sync + 'static,
    {
        Self(std::sync::Arc::new(resolver))
    }

    pub fn resolve(&self, model_id: &str) -> Option<u32> {
        (self.0)(model_id)
    }
}

/// Returns the context window (in tokens) for a known model ID.
/// Returns `None` for models that are not in a bundled catalog.
pub fn context_window_for_model(model_id: &str) -> Option<u32> {
    [Provider::OpenAI, Provider::Anthropic, Provider::OpenCode]
        .into_iter()
        .flat_map(get_static_models)
        .find(|info| info.id == model_id)
        .and_then(|info| info.context_window)
}

/// The model's catalog window, never above `cap`; `cap` when the model is not in the catalog.
pub fn context_budget(model_id: &str, cap: usize) -> usize {
    context_budget_with(model_id, cap, None)
}

/// Resolves live catalog context window first, falling back to bundled catalogs, clamped at `cap`.
pub fn context_budget_with(
    model_id: &str,
    cap: usize,
    lookup: Option<&ContextWindowLookup>,
) -> usize {
    lookup
        .and_then(|resolver| resolver.resolve(model_id))
        .or_else(|| context_window_for_model(model_id))
        .map_or(cap, |window| (window as usize).min(cap))
}

pub fn get_static_models(kind: Provider) -> Vec<ModelInfo> {
    match kind {
        Provider::OpenAI => openai_models(),
        Provider::Anthropic => anthropic_models(),
        Provider::OpenCode => crate::opencode::catalog(None),
        _ => Vec::new(),
    }
}

/// Whether `model` may be chosen for `kind`: OpenAI and Anthropic run only their curated
/// catalog; other providers list models live, so their own catalogs decide.
pub fn is_choosable(kind: &Provider, model: &str) -> bool {
    !kind.signs_in_only()
        || get_static_models(kind.clone())
            .iter()
            .any(|m| m.id == model.trim())
}

/// Explicit effort levels implemented by RushDino for a known model/transport.
/// A reasoning flag alone does not establish configurable effort support.
pub fn reasoning_efforts(kind: &Provider, model: &str) -> Vec<crate::types::ThinkingLevel> {
    use crate::types::ThinkingLevel::{High, Low, Max, Medium, Xhigh};
    match (kind, model) {
        (Provider::OpenAI, "gpt-6.2-sol" | "gpt-6.2-astra")
        | (Provider::Anthropic, "claude-opus-5-5")
        | (Provider::Antigravity, _) => vec![Low, Medium, High, Xhigh, Max],
        _ => vec![],
    }
}
