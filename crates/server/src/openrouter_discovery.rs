use std::collections::HashMap;

use rushdino_common::{AppError, Result};
use rushdino_providers::types::{ModelInfo, OpenRouterModelInfo};
use serde::Deserialize;
use serde_json::Value;

const NEW_FOR: i64 = 7 * 24 * 60 * 60;

#[derive(Deserialize)]
pub(super) struct RemoteCatalog {
    data: Vec<RemoteModel>,
}

#[derive(Deserialize)]
struct RemoteModel {
    id: String,
    name: Option<String>,
    description: Option<String>,
    context_length: Option<u32>,
    created: Option<i64>,
    pricing: Option<Value>,
    #[serde(default)]
    supported_parameters: Vec<String>,
    architecture: Option<Architecture>,
}

#[derive(Deserialize)]
struct Architecture {
    #[serde(default)]
    output_modalities: Vec<String>,
}

fn zero(value: &Value) -> bool {
    let raw = match value {
        Value::String(raw) => raw.clone(),
        Value::Number(raw) => raw.to_string(),
        _ => return false,
    };
    raw.parse::<f64>().is_ok_and(|number| number == 0.0)
        && !raw
            .split(['e', 'E'])
            .next()
            .unwrap_or("")
            .contains(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
}

fn free(pricing: Option<&Value>) -> bool {
    let Some(pricing) = pricing.and_then(Value::as_object) else {
        return false;
    };
    pricing.get("prompt").is_some_and(zero)
        && pricing.get("completion").is_some_and(zero)
        && pricing.values().all(zero)
}

fn stealth(model: &RemoteModel) -> bool {
    if model.id.to_ascii_lowercase().starts_with("stealth/") {
        return true;
    }
    let text = format!(
        "{} {}",
        model.name.as_deref().unwrap_or(""),
        model.description.as_deref().unwrap_or("")
    )
    .to_ascii_lowercase();
    text.contains("stealth model")
        && ![
            "was a stealth",
            "was previously a stealth",
            "formerly",
            "no longer",
            "previously a stealth",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
}

impl RemoteCatalog {
    pub(super) fn into_models(self) -> Result<Vec<ModelInfo>> {
        let mut models: Vec<_> = self
            .data
            .into_iter()
            .filter(|model| {
                !model.id.trim().is_empty()
                    && !model.id.contains(char::is_whitespace)
                    && model.architecture.as_ref().is_none_or(|architecture| {
                        architecture
                            .output_modalities
                            .iter()
                            .any(|modality| modality == "text")
                    })
            })
            .map(|model| {
                let metadata = OpenRouterModelInfo {
                    is_free: free(model.pricing.as_ref()),
                    is_stealth: stealth(&model),
                    created_at: model.created,
                    free_detected_at: None,
                };
                ModelInfo {
                    id: model.id,
                    name: model.name,
                    description: model.description,
                    context_window: model.context_length,
                    is_reasoning: Some(model.supported_parameters.iter().any(|parameter| {
                        matches!(parameter.as_str(), "reasoning" | "reasoning_effort")
                    })),
                    openrouter: Some(metadata),
                    is_free: None,
                    released_at: None,
                }
            })
            .collect();
        models.sort_by(|left, right| left.id.cmp(&right.id));
        models.dedup_by(|left, right| left.id == right.id);
        if models.is_empty() {
            return Err(AppError::Provider(
                "OpenRouter returned an empty text model catalog".into(),
            ));
        }
        Ok(models)
    }
}

pub(super) fn annotate(
    models: &mut [ModelInfo],
    history: &mut HashMap<String, i64>,
    initialized: bool,
    now: i64,
) {
    for model in models {
        let Some(metadata) = model
            .openrouter
            .as_mut()
            .filter(|metadata| metadata.is_free)
        else {
            continue;
        };
        let detected = *history.entry(model.id.clone()).or_insert_with(|| {
            if initialized {
                now
            } else {
                metadata
                    .created_at
                    .filter(|created| *created <= now && now.saturating_sub(*created) < NEW_FOR)
                    .unwrap_or(0)
            }
        });
        metadata.free_detected_at = (detected > 0).then_some(detected);
    }
}
