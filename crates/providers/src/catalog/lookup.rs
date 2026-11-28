use crate::types::ModelInfo;
use rushdino_common::config::{AuthMethod, Provider};

use super::{
    anthropic::{anthropic_models, is_adaptive_anthropic_model},
    openai::{openai_api_key_models, openai_codex_only_models},
};

/// Returns the static model catalog filtered to match the given authentication method.
///
/// For `Provider::OpenAI`:
///   - `AuthMethod::OAuth`   → Codex models (OpenAI API models + Codex-only variants)
///   - everything else       → standard OpenAI API-key models (excluding Codex-only variants)
///
/// All other providers ignore `auth` and return the full list.
pub fn get_static_models_for_auth(kind: Provider, auth: &AuthMethod) -> Vec<ModelInfo> {
    match kind {
        Provider::OpenAI => {
            if *auth == AuthMethod::OAuth {
                let mut models = openai_api_key_models();
                for codex_model in openai_codex_only_models() {
                    if let Some(existing) = models.iter_mut().find(|m| m.id == codex_model.id) {
                        // Prefer the codex entry when IDs overlap.
                        *existing = codex_model;
                    } else {
                        models.push(codex_model);
                    }
                }
                models
            } else {
                openai_api_key_models()
            }
        }
        _ => get_static_models(kind.clone()),
    }
}

/// Returns the context window (in tokens) for a known model ID.
/// Returns `None` for models that are not in the static catalog.
pub fn context_window_for_model(model_id: &str) -> Option<u32> {
    let all_models: Vec<ModelInfo> = [Provider::OpenAI, Provider::Anthropic]
        .into_iter()
        .flat_map(get_static_models)
        .collect();

    all_models
        .into_iter()
        .find(|info| info.id == model_id)
        .and_then(|info| info.context_window)
}

/// The model's catalog window, never above `cap`; `cap` when the model is not in the catalog.
pub fn context_budget(model_id: &str, cap: usize) -> usize {
    context_window_for_model(model_id).map_or(cap, |window| (window as usize).min(cap))
}

pub fn get_static_models(kind: Provider) -> Vec<ModelInfo> {
    match kind {
        Provider::OpenAI => {
            let mut models = openai_api_key_models();
            for codex_model in openai_codex_only_models() {
                if let Some(existing) = models.iter_mut().find(|m| m.id == codex_model.id) {
                    *existing = codex_model;
                } else {
                    models.push(codex_model);
                }
            }
            models
        }
        Provider::Anthropic => anthropic_models(),
        Provider::OpenCode => crate::opencode::catalog(None),
        _ => Vec::new(),
    }
}

/// Explicit effort levels implemented by RushDino for a known model/transport.
/// A reasoning flag alone does not establish configurable effort support.
pub fn reasoning_efforts(kind: &Provider, model: &str) -> Vec<crate::types::ThinkingLevel> {
    use crate::types::ThinkingLevel::{High, Low, Max, Medium, Minimal, Xhigh};
    match kind {
        Provider::OpenAI => match model {
            "gpt-6.2-sol" | "gpt-6.1-sol" | "gpt-6.1-terra" | "gpt-6-astra" | "gpt-6-sol"
            | "gpt-6-luna" | "gpt-5.6-sol" | "gpt-5.6-terra" | "gpt-5.6-luna"
            | "gpt-5.6-cyber" => {
                vec![Low, Medium, High, Xhigh, Max]
            }
            "gpt-5-pro" | "o3-pro" => vec![High],
            "gpt-5.5-pro" | "gpt-5.4-pro" | "gpt-5.2-pro" => vec![Medium, High, Xhigh],
            "gpt-5.5" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.4-nano" | "gpt-5.2"
            | "gpt-5.3-codex" | "gpt-5.2-codex" | "gpt-5.1-codex-max" => {
                vec![Low, Medium, High, Xhigh]
            }
            "gpt-5" | "gpt-5-mini" | "gpt-5-nano" => vec![Minimal, Low, Medium, High],
            "gpt-5.1" | "gpt-5.1-codex" | "gpt-5.1-codex-mini" | "gpt-5-codex" | "o1" | "o3"
            | "o3-mini" | "o4-mini" => vec![Low, Medium, High],
            _ => vec![],
        },
        Provider::Anthropic if is_adaptive_anthropic_model(model) => {
            if model.starts_with("claude-opus-4-6") || model.starts_with("claude-sonnet-4-6") {
                vec![Low, Medium, High, Max]
            } else {
                vec![Low, Medium, High, Xhigh, Max]
            }
        }
        Provider::Anthropic
            if anthropic_models()
                .iter()
                .any(|m| m.id == model && m.is_reasoning == Some(true)) =>
        {
            vec![Low, Medium, High]
        }
        _ => vec![],
    }
}
