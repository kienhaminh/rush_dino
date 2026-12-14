use crate::types::ModelInfo;

use super::entry;

// ChatGPT allowlist shared by the picker, Codex CLI and subscription discovery.
const MODELS: &[(&str, &str, &str)] = &[
    (
        super::DEFAULT_MAIN_MODEL,
        "GPT-6.3 Astra",
        "Flagship for complex coding, design and research",
    ),
    (
        "gpt-6.2-astra",
        "GPT-6.2 Astra",
        "Earlier Astra for complex reasoning and coding",
    ),
    (
        "gpt-6.2-sol",
        "GPT-6.2 Sol",
        "Everyday reasoning, coding and agentic work",
    ),
];

pub(super) fn listed(model: &str) -> bool {
    MODELS.iter().any(|&(id, _, _)| id == model)
}

pub(super) fn openai_models() -> Vec<ModelInfo> {
    MODELS
        .iter()
        .map(|&(id, name, description)| entry(id, name, description, 1_050_000, true))
        .collect()
}
