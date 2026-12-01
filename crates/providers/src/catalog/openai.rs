use crate::types::ModelInfo;

use super::entry;

/// The curated OpenAI catalog: the only models OpenAI sign-in can run.
pub(super) fn openai_models() -> Vec<ModelInfo> {
    vec![
        entry(
            "gpt-6.2-sol",
            "GPT-6.2 Sol",
            "Current default flagship model for reasoning, coding, and agentic work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6.2-astra",
            "GPT-6.2 Astra",
            "Most capable model for complex reasoning and coding",
            1_050_000,
            true,
        ),
    ]
}
