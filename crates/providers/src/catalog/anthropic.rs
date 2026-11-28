use crate::types::ModelInfo;

use super::entry;

pub(super) fn anthropic_models() -> Vec<ModelInfo> {
    vec![
        entry(
            "claude-fable-5-2",
            "Claude Fable 5.2",
            "Demanding reasoning and long-horizon agentic work",
            1_000_000,
            true,
        ),
        entry(
            "claude-sonnet-5-5",
            "Claude Sonnet 5.5",
            "Balanced speed and intelligence",
            1_000_000,
            true,
        ),
        entry(
            "claude-haiku-5-5",
            "Claude Haiku 5.5",
            "High-volume, latency-sensitive tasks",
            1_000_000,
            true,
        ),
        // --- Current and previous models ---
        entry(
            "claude-fable-5-1",
            "Claude Fable 5.1",
            "Demanding reasoning and long-horizon agentic work",
            1_000_000,
            true,
        ),
        entry(
            "claude-opus-5-5",
            "Claude Opus 5.5",
            "Long-running agentic coding and knowledge work",
            1_000_000,
            true,
        ),
        entry(
            "claude-sonnet-5",
            "Claude Sonnet 5",
            "Best combination of speed and intelligence",
            1_000_000,
            true,
        ),
        // --- Claude 4.6 family ---
        entry(
            "claude-opus-4-6",
            "Claude Opus 4.6",
            "Flagship Claude model for complex reasoning and tool use",
            1_000_000,
            true,
        ),
        entry(
            "claude-sonnet-4-6",
            "Claude Sonnet 4.6",
            "High-intelligence model for fast, strong reasoning",
            1_000_000,
            true,
        ),
        // --- Claude 4.5 family ---
        entry(
            "claude-opus-4-5-20250620",
            "Claude Opus 4.5",
            "Powerful reasoning model with extended thinking",
            200_000,
            true,
        ),
        entry(
            "claude-sonnet-4-5-20250514",
            "Claude Sonnet 4.5",
            "Balanced intelligence and speed with extended thinking",
            200_000,
            true,
        ),
        entry(
            "claude-haiku-4-5-20251001",
            "Claude Haiku 4.5",
            "Fast, cost-effective model for lightweight tasks",
            200_000,
            true,
        ),
        // --- Legacy ---
        entry(
            "claude-3-7-sonnet-20250219",
            "Claude 3.7 Sonnet",
            "Extended thinking model with hybrid reasoning (Legacy)",
            200_000,
            true,
        ),
        entry(
            "claude-3-5-sonnet-20241022",
            "Claude 3.5 Sonnet",
            "High-intelligence model (Legacy 2024 version)",
            200_000,
            false,
        ),
        entry(
            "claude-3-5-haiku-20241022",
            "Claude 3.5 Haiku",
            "Fastest, most cost-effective model",
            200_000,
            false,
        ),
        entry(
            "claude-3-opus-20240229",
            "Claude 3 Opus",
            "Powerful model for highly complex tasks",
            200_000,
            false,
        ),
    ]
}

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
