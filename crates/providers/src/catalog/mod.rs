use crate::types::ModelInfo;
#[cfg(test)]
use rushdino_common::config::Provider;

mod anthropic;
mod lookup;
mod openai;

pub use rushdino_common::config::DEFAULT_OPENAI_MODEL as DEFAULT_MAIN_MODEL;
pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-opus-5-5";
/// Context budget, in tokens, when the operator sets no `agent.max_context_tokens`.
pub const DEFAULT_CONTEXT_CAP: usize = 272_000;

pub use anthropic::is_adaptive_anthropic_model;
pub use lookup::{
    context_budget, context_budget_with, context_window_for_model, get_static_models, is_choosable,
    reasoning_efforts, turn_output_tokens, ContextWindowLookup, DEFAULT_TURN_OUTPUT_TOKENS,
    LARGE_TURN_OUTPUT_TOKENS,
};

pub(super) fn entry(
    id: &str,
    name: &str,
    description: &str,
    context_window: u32,
    is_reasoning: bool,
) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: Some(name.into()),
        description: Some(description.into()),
        context_window: Some(context_window),
        is_reasoning: Some(is_reasoning),
        openrouter: None,
        is_free: None,
        released_at: None,
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
