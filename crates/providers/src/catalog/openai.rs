use crate::types::ModelInfo;

use super::entry;

pub(super) fn openai_api_key_models() -> Vec<ModelInfo> {
    vec![
        entry(
            "gpt-6.2-sol",
            "GPT-6.2 Sol",
            "Current default flagship model for reasoning, coding, and agentic work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6.1-sol",
            "GPT-6.1 Sol",
            "Near-Astra performance for complex work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6.1-terra",
            "GPT-6.1 Terra",
            "Visual reasoning, computer use, and writing",
            1_050_000,
            true,
        ),
        // --- GPT-6 family ---
        entry(
            "gpt-6-astra",
            "GPT-6 Astra",
            "Most capable model for complex reasoning and coding",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6-sol",
            "GPT-6 Sol",
            "GPT-6 model for complex coding and agentic workflows",
            1_050_000,
            true,
        ),
        entry(
            "gpt-6-luna",
            "GPT-6 Luna",
            "Most efficient GPT-6 model for high-volume tasks",
            1_050_000,
            true,
        ),
        // --- GPT-5.6 family ---
        entry(
            "gpt-5.6-sol",
            "GPT-5.6 Sol",
            "Flagship model for complex professional work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-5.6-terra",
            "GPT-5.6 Terra",
            "Balanced intelligence and cost",
            1_050_000,
            true,
        ),
        entry(
            "gpt-5.6-luna",
            "GPT-5.6 Luna",
            "Cost-sensitive, high-volume workloads",
            1_050_000,
            true,
        ),
        entry(
            "gpt-5.6-cyber",
            "GPT-5.6 Cyber",
            "Advanced cybersecurity model for authorized vulnerability research",
            1_050_000,
            true,
        ),
        // --- GPT-5.5 family ---
        entry(
            "gpt-5.5",
            "GPT-5.5",
            "Flagship model for coding and professional work",
            1_050_000,
            true,
        ),
        entry(
            "gpt-5.5-pro",
            "GPT-5.5 Pro",
            "Professional model for coding and professional work",
            1_050_000,
            true,
        ),
        // --- GPT-5.4 family ---
        entry(
            "gpt-5.4-pro",
            "GPT-5.4 Pro",
            "Extended-context frontier reasoning model",
            1_050_000,
            true,
        ),
        entry("gpt-5.4", "GPT-5.4", "Frontier reasoning model", 272_000, true),
        entry("gpt-5.4-mini", "GPT-5.4 Mini", "Fast frontier reasoning model", 400_000, true),
        entry("gpt-5.4-nano", "GPT-5.4 Nano", "Lightweight frontier reasoning model", 400_000, true),
        // --- GPT-5.x family ---
        entry("gpt-5.2", "GPT-5.2", "Strong reasoning model", 400_000, true),
        entry("gpt-5.2-pro", "GPT-5.2 Pro", "Pro-tier reasoning model", 400_000, true),
        entry("gpt-5.1", "GPT-5.1", "Solid general-purpose reasoning model", 400_000, true),
        // --- GPT-5 family ---
        entry("gpt-5", "GPT-5", "Flagship reasoning model", 400_000, true),
        entry("gpt-5-pro", "GPT-5 Pro", "Professional reasoning model", 400_000, true),
        entry("gpt-5-mini", "GPT-5 Mini", "Lightweight flagship reasoning model", 400_000, true),
        entry("gpt-5-nano", "GPT-5 Nano", "Smallest flagship reasoning model", 400_000, true),
        // --- GPT-4.1 family ---
        entry("gpt-4.1", "GPT-4.1", "Large-context non-reasoning model", 1_047_576, false),
        entry(
            "gpt-4.1-mini",
            "GPT-4.1 Mini",
            "Fast, efficient non-reasoning model",
            1_047_576,
            false,
        ),
        entry("gpt-4.1-nano", "GPT-4.1 Nano", "Cheapest non-reasoning model", 1_047_576, false),
        // --- o-series reasoning ---
        entry("o4-mini", "o4 Mini", "Compact reasoning model", 200_000, true),
        entry("o3", "o3", "Strong reasoning model", 200_000, true),
        entry("o3-pro", "o3 Pro", "Pro-tier reasoning model", 200_000, true),
        entry("o3-mini", "o3 Mini", "Fast reasoning model for coding/math", 200_000, true),
        // --- Legacy ---
        entry("gpt-4o", "GPT-4o", "Omni model (Legacy)", 128_000, false),
        entry("gpt-4o-mini", "GPT-4o Mini", "Small omni model (Legacy)", 128_000, false),
        entry("o1", "o1", "Reasoning model (Legacy)", 200_000, true),
    ]
}

pub(super) fn openai_codex_only_models() -> Vec<ModelInfo> {
    vec![
        // gpt-5.4 is also in api_key_models but Codex overrides with higher context
        entry(
            "gpt-5.4",
            "GPT-5.4",
            "Codex model — requires Codex (OAuth) authentication",
            1_050_000,
            true,
        ),
        entry(
            "gpt-5.3-codex",
            "GPT-5.3 Codex",
            "Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
        entry(
            "gpt-5.3-codex-spark",
            "GPT-5.3 Codex Spark",
            "Lightweight Codex model — requires Codex (OAuth) authentication",
            128_000,
            true,
        ),
        entry(
            "gpt-5.2-codex",
            "GPT-5.2 Codex",
            "Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
        entry(
            "gpt-5.1-codex",
            "GPT-5.1 Codex",
            "Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
        entry(
            "gpt-5.1-codex-max",
            "GPT-5.1 Codex Max",
            "High-capacity Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
        entry(
            "gpt-5.1-codex-mini",
            "GPT-5.1 Codex Mini",
            "Compact Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
        entry(
            "gpt-5-codex",
            "GPT-5 Codex",
            "Codex model — requires Codex (OAuth) authentication",
            400_000,
            true,
        ),
    ]
}
