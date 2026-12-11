use crate::types::ModelInfo;

use super::entry;

/// The curated OpenAI catalog: the only models OpenAI sign-in can run.
pub(super) fn openai_models() -> Vec<ModelInfo> {
    vec![
        entry(
            super::DEFAULT_MAIN_MODEL,
            "GPT-6.3 Astra",
            "Default flagship model for complex coding, design, and research",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6.2-sol",
            "GPT-6.2 Sol",
            "Efficient model for everyday reasoning, coding, and agentic work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6.2-astra",
            "GPT-6.2 Astra",
            "Earlier Astra model for complex reasoning and coding",
            1_050_000,
            true,
        ),
    ]
}
