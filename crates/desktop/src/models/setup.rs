//! Bot Setup controls in the chat inspector (web `BotModelSettings`): the provider model
//! catalog and the reasoning effort choices it allows.

use serde::{Deserialize, Serialize};

/// One model in a provider profile's catalog (`/api/providers/:id/models`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableModel {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// `None` when the catalog does not say; empty when the model takes no effort.
    #[serde(default)]
    pub reasoning_efforts: Option<Vec<String>>,
    /// Set when the catalog knows the model costs nothing per token.
    #[serde(default)]
    pub is_free: Option<bool>,
    /// What it is good for, in its provider's words.
    #[serde(default)]
    pub description: Option<String>,
    /// When it came out, in Unix seconds, when the catalog says; [`Self::released`] also knows
    /// where OpenRouter's says it.
    #[serde(default)]
    pub released_at: Option<i64>,
    #[serde(default)]
    pub openrouter: Option<OpenRouterFacts>,
}

/// What OpenRouter's catalog says apart from the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRouterFacts {
    #[serde(default)]
    pub created_at: Option<i64>,
}

impl AvailableModel {
    pub fn is_free(&self) -> bool {
        self.is_free == Some(true)
    }

    pub fn released(&self) -> Option<i64> {
        self.released_at
            .or_else(|| self.openrouter.as_ref()?.created_at)
    }

    /// Display name; a free model drops the "(FREE)" suffix because its Free tag says it.
    pub fn label(&self) -> String {
        let label = model_display_name(&self.id, self.name.as_deref());
        let base = label
            .len()
            .checked_sub(" (FREE)".len())
            .and_then(|at| label.split_at_checked(at));
        match base {
            Some((base, end)) if self.is_free() && end.eq_ignore_ascii_case(" (FREE)") => {
                base.to_owned()
            }
            _ => label,
        }
    }
}

/// Partial bot update sent as `POST /api/bots` with `create: false`; empty strings clear
/// a field (`effort: ""` returns the bot to the Medium default). There is no Auto model.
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

    /// Also returns effort to the Medium default (the new model does not offer the saved one).
    pub fn clearing_effort(mut self) -> Self {
        self.effort = Some(String::new());
        self
    }

    /// Shows the patch on the local bot at once, so the Setup controls do not wait on the
    /// save; the agents refresh after it brings back the server's view.
    pub fn apply_to(&self, agent: &mut crate::models::AgentSummary) {
        let set = |value: &String| Some(value.clone()).filter(|v| !v.is_empty());
        if let Some(profile_id) = &self.profile_id {
            agent.profile_id = set(profile_id);
        }
        if let Some(model) = &self.model {
            agent.model = set(model);
        }
        if let Some(effort) = &self.effort {
            agent.effort = set(effort);
        }
    }

    pub fn effort(agent_id: &str, effort: &str) -> Self {
        Self {
            name: agent_id.to_owned(),
            create: false,
            profile_id: None,
            model: None,
            effort: Some(effort.to_owned()),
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
            && prev
                .split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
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
    let label = if out.is_empty() {
        id.to_owned()
    } else {
        out.join(" ")
    };
    match tag {
        Some(tag) => format!("{label} ({})", tag.to_uppercase()),
        None => label,
    }
}

/// What a bot with no saved effort runs at (the harness default), so the picker shows it.
pub const DEFAULT_EFFORT: &str = "medium";
/// A bot's saved effort, or `None` when it is unset or not a level (a legacy `default`).
pub fn saved_effort(raw: Option<&str>) -> Option<&str> {
    raw.filter(|e| effort_label(e) != "Default")
}

/// The only efforts the picker offers, in order.
const PICKER_EFFORTS: [&str; 3] = ["low", "medium", "high"];

pub fn effort_label(effort: &str) -> &'static str {
    match effort {
        "off" => "Off",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        "adaptive" => "Adaptive",
        _ => "Default",
    }
}

/// Both the Setup summary and the picker fall back to the first available level
/// when the model does not offer the default.
pub fn selected_effort_index(options: &[String], saved: Option<&str>) -> usize {
    let current = saved_effort(saved).unwrap_or(DEFAULT_EFFORT);
    options.iter().position(|e| e == current).unwrap_or(0)
}

/// Effort choices for the bot's model: Low, Medium and High, limited to those its catalog
/// lists (all three when the catalog is silent). A model offering none of them has no choice
/// (`unsupported`). A saved effort outside the list stays shown so the current state is visible.
pub fn effort_options(
    models: Option<&[AvailableModel]>,
    model_id: Option<&str>,
    current: Option<&str>,
) -> (Vec<String>, bool) {
    let catalog = models
        .zip(model_id)
        .and_then(|(models, id)| models.iter().find(|m| m.id == id))
        .and_then(|m| m.reasoning_efforts.as_ref());
    let mut options: Vec<String> = PICKER_EFFORTS
        .iter()
        .filter(|e| catalog.is_none_or(|listed| listed.iter().any(|l| l == *e)))
        .map(|e| (*e).to_owned())
        .collect();
    let unsupported = options.is_empty();
    if !unsupported
        && let Some(current) = saved_effort(current)
        && !options.iter().any(|o| o == current)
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
            reasoning_efforts: efforts.map(|e| e.iter().map(|s| (*s).to_owned()).collect()),
            ..AvailableModel::default()
        }
    }

    #[test]
    fn a_free_catalog_model_is_tagged_once() {
        let parse = |v: serde_json::Value| serde_json::from_value::<AvailableModel>(v).unwrap();
        let free =
            parse(serde_json::json!({ "id": "big-pickle", "name": "Big Pickle", "is_free": true }));
        assert!(free.is_free());
        assert_eq!(free.label(), "Big Pickle");
        // The Free tag replaces the "(FREE)" the display name derives from a `:free` id.
        let routed = parse(serde_json::json!({ "id": "deepseek-chat:free", "is_free": true }));
        assert_eq!(routed.label(), "DeepSeek Chat");
        let named =
            serde_json::json!({ "id": "q", "name": "Qwen: Qwen3 Coder (free)", "is_free": true });
        assert_eq!(parse(named).label(), "Qwen3 Coder");
        assert!(!parse(serde_json::json!({ "id": "gpt", "is_free": false })).is_free());
        assert!(!parse(serde_json::json!({ "id": "gpt" })).is_free());
    }

    #[test]
    fn effort_patch_keeps_the_local_model() {
        let mut agent: crate::models::AgentSummary = serde_json::from_value(serde_json::json!({
            "id": "main", "name": "Dino", "profileId": "codex", "model": "gpt", "effort": "low"
        }))
        .unwrap();
        AgentSetupPatch::effort("main", "high").apply_to(&mut agent);
        assert_eq!(
            (
                agent.profile_id.as_deref(),
                agent.model.as_deref(),
                agent.effort.as_deref()
            ),
            (Some("codex"), Some("gpt"), Some("high"))
        );
        AgentSetupPatch::model("main", "codex", "gpt")
            .clearing_effort()
            .apply_to(&mut agent);
        assert_eq!(agent.effort, None);
    }

    #[test]
    fn model_display_name_matches_the_web_rules() {
        assert_eq!(
            model_display_name("claude-sonnet-4-5-20250929", None),
            "Claude Sonnet 4.5"
        );
        assert_eq!(model_display_name("openai/gpt-5-mini", None), "GPT 5 Mini");
        assert_eq!(
            model_display_name("deepseek-chat:free", None),
            "DeepSeek Chat (FREE)"
        );
        assert_eq!(
            model_display_name("x", Some("Google: Gemini 2.5 Pro")),
            "Gemini 2.5 Pro"
        );
        assert_eq!(model_display_name("x", Some("GPT-6.2 Sol")), "GPT-6.2 Sol");
    }

    #[test]
    fn effort_options_are_low_medium_high_within_the_model_catalog() {
        let models = [
            model("gpt", Some(&["minimal", "low", "high", "xhigh"])),
            model("plain", Some(&[])),
            model("adaptive", Some(&["adaptive"])),
            model("quiet", None),
        ];
        assert_eq!(
            effort_options(Some(&models), Some("gpt"), None),
            (vec!["low".into(), "high".into()], false)
        );
        assert_eq!(
            effort_options(Some(&models), Some("plain"), None),
            (vec![], true)
        );
        assert_eq!(
            effort_options(Some(&models), Some("adaptive"), None),
            (vec![], true)
        );
        assert_eq!(
            effort_options(Some(&models), Some("quiet"), None),
            (vec!["low".into(), "medium".into(), "high".into()], false)
        );
    }

    #[test]
    fn unsaved_effort_shows_as_medium() {
        let (options, _) = effort_options(None, Some("gpt"), None);
        assert_eq!(options[selected_effort_index(&options, None)], "medium");
        assert_eq!(
            options[selected_effort_index(&options, Some("high"))],
            "high"
        );
        assert_eq!(selected_effort_index(&options[2..], None), 0);
        assert_eq!(DEFAULT_EFFORT, "medium");
        assert_eq!(effort_label(DEFAULT_EFFORT), "Medium");
        assert_eq!(saved_effort(Some("default")), None);
        assert_eq!(saved_effort(Some("")), None);
        assert_eq!(saved_effort(Some("high")), Some("high"));
    }

    #[test]
    fn saved_effort_outside_the_catalog_stays_selectable() {
        let models = [model("gpt", Some(&["low"]))];
        let (options, _) = effort_options(Some(&models), Some("gpt"), Some("max"));
        assert_eq!(options.last().map(String::as_str), Some("max"));
    }

    #[test]
    fn setup_patches_pin_a_model_and_clear_effort_with_empty_strings() {
        let pinned =
            serde_json::to_value(AgentSetupPatch::model("main", "claude", "claude-opus-5-5"))
                .unwrap();
        assert_eq!(
            pinned,
            serde_json::json!({"name": "main", "create": false, "profileId": "claude", "model": "claude-opus-5-5"})
        );
        let effort =
            serde_json::to_value(AgentSetupPatch::effort("builder", DEFAULT_EFFORT)).unwrap();
        assert_eq!(
            effort,
            serde_json::json!({"name": "builder", "create": false, "effort": "medium"})
        );
        let cleared =
            serde_json::to_value(AgentSetupPatch::model("main", "c", "m").clearing_effort())
                .unwrap();
        assert_eq!(cleared["effort"], "");
    }
}
