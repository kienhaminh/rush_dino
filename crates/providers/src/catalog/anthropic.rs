use crate::types::ModelInfo;

use super::entry;

/// The curated Anthropic catalog: the only model Claude sign-in can run.
pub(super) fn anthropic_models() -> Vec<ModelInfo> {
    vec![entry(
        "claude-opus-5-5",
        "Claude Opus 5.5",
        "Long-running agentic coding and knowledge work",
        1_000_000,
        true,
    )]
}

/// Claude models that take adaptive thinking. Wider than the curated catalog: OpenCode routes
/// other Claude models through the same request shaping.
pub fn is_adaptive_anthropic_model(model: &str) -> bool {
    [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-haiku-5-5",
        "claude-sonnet-5",
        "claude-opus-4-6",
        "claude-sonnet-4-6",
    ]
    .iter()
    .any(|id| {
        model == *id
            || model
                .strip_prefix(id)
                .is_some_and(|suffix| suffix.starts_with('-'))
    })
}
