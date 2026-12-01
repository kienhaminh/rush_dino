//! Bot Setup controls in the chat inspector (web `BotModelSettings`): the provider model
//! catalog and the reasoning effort choices it allows.

use serde::{Deserialize, Serialize};

/// One model in a provider profile's catalog (`/api/providers/:id/models`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AvailableModel {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// `None` when the catalog does not say; empty when the model takes no effort.
    #[serde(default)]
    pub reasoning_efforts: Option<Vec<String>>,
}

impl AvailableModel {
    pub fn label(&self) -> String {
        model_display_name(&self.id, self.name.as_deref())
    }
}

/// Partial bot update sent as `POST /api/agents` with `create: false`; empty strings clear
/// a field (`effort: ""` returns the bot to Default). There is no Auto model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSetupPatch {
    pub name: String,
    pub create: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl AgentSetupPatch {
    pub fn model(agent_id: &str, profile_id: &str, model: &str) -> Self {
        Self {
            name: agent_id.to_owned(),
            create: false,
            profile_id: Some(profile_id.to_owned()),
            model: Some(model.to_owned()),
            effort: None,
        }
    }

    /// Also returns effort to Default (the new model does not offer the saved one).
    pub fn clearing_effort(mut self) -> Self {
        self.effort = Some(String::new());
        self
    }

    pub fn effort(agent_id: &str, effort: &str) -> Self {
        Self {
            name: agent_id.to_owned(),
            create: false,
            profile_id: None,
            model: None,
            effort: Some(if effort == DEFAULT_EFFORT { String::new() } else { effort.to_owned() }),
        }
    }
}

/// The model's readable name (web `modelDisplayName`): the provider's own name without an
/// OpenRouter-style `Vendor: ` prefix, else one built from the id
/// (`claude-sonnet-4-5-20250929` → `Claude Sonnet 4.5`).
pub fn model_display_name(id: &str, name: Option<&str>) -> String {
    if let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) {
        if let Some((vendor, rest)) = name.split_once(": ")
            && !vendor.is_empty()
            && vendor.chars().count() <= 30
            && !vendor.contains(':')
        {
            return rest.trim_start().to_owned();
        }
        return name.to_owned();
    }
    let base = id.rsplit('/').next().unwrap_or(id);
    let (stem, tag) = match base.split_once(':') {
        Some((stem, tag)) => (stem, Some(tag)),
        None => (base, None),
    };
    let mut stem = stem.to_owned();
    if let Some(i) = stem.rfind(['-', '_'])
        && stem.len() - i - 1 == 8
        && stem[i + 1..].chars().all(|c| c.is_ascii_digit())
    {
        stem.truncate(i);
    }
    for suffix in ["-latest", "_latest"] {
        if let Some(cut) = stem.strip_suffix(suffix) {
            stem = cut.to_owned();
        }
    }
    let mut out: Vec<String> = Vec::new();
    for word in stem.split(['-', '_', ' ']).filter(|w| !w.is_empty()) {
        let is_number = word.chars().all(|c| c.is_ascii_digit());
        if is_number
            && let Some(prev) = out.last_mut()
            && prev.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            prev.push('.');
            prev.push_str(word);
            continue;
        }
        let lower = word.to_ascii_lowercase();
        out.push(match lower.as_str() {
            "deepseek" => "DeepSeek".to_owned(),
            "minimax" => "MiniMax".to_owned(),
            "openai" => "OpenAI".to_owned(),
            "xai" => "xAI".to_owned(),
            "gpt" | "glm" | "ai" | "vl" | "xl" => word.to_ascii_uppercase(),
            _ => {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|f| f.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        });
    }
    let label = if out.is_empty() { id.to_owned() } else { out.join(" ") };
    match tag {
        Some(tag) => format!("{label} ({})", tag.to_uppercase()),
        None => label,
    }
}

pub const DEFAULT_EFFORT: &str = "default";
const FALLBACK_EFFORTS: [&str; 6] = ["off", "low", "medium", "high", "xhigh", "max"];

pub fn effort_label(effort: &str) -> &'static str {
    match effort {
        "off" => "Off",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "adaptive" => "Adaptive",
        _ => "Default",
    }
}

/// Effort choices for the bot's model: `Default`, then `Off` plus the catalog's efforts (or
/// a fallback list when the catalog is silent). A model without efforts offers only
/// `Default` (`unsupported`). A saved effort outside the list stays selectable.
pub fn effort_options(
    models: Option<&[AvailableModel]>,
    model_id: Option<&str>,
    current: Option<&str>,
) -> (Vec<String>, bool) {
    let catalog = models
        .zip(model_id)
        .and_then(|(models, id)| models.iter().find(|m| m.id == id))
        .and_then(|m| m.reasoning_efforts.as_ref());
    let unsupported = catalog.is_some_and(|e| e.is_empty());
    let mut options = vec![DEFAULT_EFFORT.to_owned()];
    if !unsupported {
        match catalog {
            Some(efforts) => {
                options.push("off".to_owned());
                options.extend(efforts.iter().cloned());
            }
            None => options.extend(FALLBACK_EFFORTS.iter().map(|e| (*e).to_owned())),
        }
    }
    if let Some(current) = current.filter(|c| !c.is_empty())
        && !options.iter().any(|o| o == current)
        && effort_label(current) != "Default"
    {
        options.push(current.to_owned());
    }
    (options, unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, efforts: Option<&[&str]>) -> AvailableModel {
        AvailableModel {
            id: id.to_owned(),
            name: None,
            reasoning_efforts: efforts.map(|e| e.iter().map(|s| (*s).to_owned()).collect()),
        }
    }

    #[test]
    fn model_display_name_matches_the_web_rules() {
        assert_eq!(model_display_name("claude-sonnet-4-5-20250929", None), "Claude Sonnet 4.5");
        assert_eq!(model_display_name("openai/gpt-5-mini", None), "GPT 5 Mini");
        assert_eq!(model_display_name("deepseek-chat:free", None), "DeepSeek Chat (FREE)");
        assert_eq!(model_display_name("x", Some("Google: Gemini 2.5 Pro")), "Gemini 2.5 Pro");
        assert_eq!(model_display_name("x", Some("GPT-6.2 Sol")), "GPT-6.2 Sol");
    }

    #[test]
    fn effort_options_follow_the_model_catalog() {
        let models = [model("gpt", Some(&["low", "high"])), model("plain", Some(&[])), model("quiet", None)];
        assert_eq!(
            effort_options(Some(&models), Some("gpt"), None),
            (vec!["default".into(), "off".into(), "low".into(), "high".into()], false)
        );
        assert_eq!(effort_options(Some(&models), Some("plain"), None), (vec!["default".into()], true));
        let (fallback, unsupported) = effort_options(Some(&models), Some("quiet"), None);
        assert_eq!(fallback.len(), 1 + FALLBACK_EFFORTS.len());
        assert!(!unsupported);
    }

    #[test]
    fn saved_effort_outside_the_catalog_stays_selectable() {
        let models = [model("gpt", Some(&["low"]))];
        let (options, _) = effort_options(Some(&models), Some("gpt"), Some("max"));
        assert_eq!(options.last().map(String::as_str), Some("max"));
    }

    #[test]
    fn setup_patches_pin_a_model_and_clear_effort_with_empty_strings() {
        let pinned = serde_json::to_value(AgentSetupPatch::model("main", "claude", "claude-opus-5-5")).unwrap();
        assert_eq!(pinned, serde_json::json!({"name": "main", "create": false, "profileId": "claude", "model": "claude-opus-5-5"}));
        let effort = serde_json::to_value(AgentSetupPatch::effort("builder", DEFAULT_EFFORT)).unwrap();
        assert_eq!(effort, serde_json::json!({"name": "builder", "create": false, "effort": ""}));
    }
}
