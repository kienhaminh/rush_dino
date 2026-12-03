//! Pure domain rules for the event triggers dialog: trust framing, test event
//! synthesis, delivery status labels, and validated request bodies.

use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct EventTriggerItem {
    pub id: String,
    pub name: String,
    pub target_bot_id: String,
    pub source: String,
    pub event_filter: String,
    pub prompt_template: String,
    pub trust_level: String,
    pub cooldown_seconds: i64,
    pub enabled: bool,
    pub last_fired_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct EventTriggerDeliveryItem {
    pub id: String,
    pub trigger_id: String,
    pub event_type: String,
    pub dedupe_key: Option<String>,
    pub status: String,
    pub message_id: Option<String>,
    pub detail: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FireTriggerOutcome {
    pub trigger: EventTriggerItem,
    pub delivery: EventTriggerDeliveryItem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
    External,
    Operator,
}

impl TrustLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Operator => "operator",
        }
    }

    pub fn from_saved(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("operator") {
            Self::Operator
        } else {
            Self::External
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::External => "External (untrusted)",
            Self::Operator => "Operator (trusted)",
        }
    }
}

pub fn trust_label(raw: &str) -> &'static str {
    TrustLevel::from_saved(raw).label()
}

pub fn delivery_status_label(raw: &str) -> String {
    match raw {
        "dispatched" => "Dispatched".to_owned(),
        "blocked" => "Blocked".to_owned(),
        "filtered" => "Filtered out".to_owned(),
        "deduped" => "Deduped".to_owned(),
        "cooldown" => "Cooldown".to_owned(),
        other => crate::views::routines::model::status_label(other),
    }
}

pub fn cooldown_label(seconds: i64) -> String {
    if seconds <= 0 {
        "No cooldown".to_owned()
    } else if seconds >= 3600 && seconds % 3600 == 0 {
        format!("{}h cooldown", seconds / 3600)
    } else if seconds >= 60 && seconds % 60 == 0 {
        format!("{}m cooldown", seconds / 60)
    } else {
        format!("{seconds}s cooldown")
    }
}

/// Synthesizes a concrete `eventType` for a manual test fire so it satisfies the
/// trigger's first filter pattern when possible.
pub fn default_test_event(event_filter: &str) -> String {
    let first = event_filter
        .split(',')
        .map(str::trim)
        .find(|p| !p.is_empty())
        .unwrap_or("*");
    if first == "*" {
        "manual.test".to_owned()
    } else if let Some(prefix) = first.strip_suffix(".*") {
        format!("{prefix}.test")
    } else {
        first.to_owned()
    }
}

/// Editable fields for creating or updating an event trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerDraft {
    pub name: String,
    pub source: String,
    pub event_filter: String,
    pub prompt_template: String,
    pub trust_level: TrustLevel,
    pub cooldown_seconds: String,
    pub enabled: bool,
}

impl TriggerDraft {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            source: "github".to_owned(),
            event_filter: "*".to_owned(),
            prompt_template: "Handle {{event}} cleanly:\n{{payload}}".to_owned(),
            trust_level: TrustLevel::External,
            cooldown_seconds: "60".to_owned(),
            enabled: true,
        }
    }

    pub fn from_trigger(trigger: &EventTriggerItem) -> Self {
        Self {
            name: trigger.name.clone(),
            source: trigger.source.clone(),
            event_filter: trigger.event_filter.clone(),
            prompt_template: trigger.prompt_template.clone(),
            trust_level: TrustLevel::from_saved(&trigger.trust_level),
            cooldown_seconds: trigger.cooldown_seconds.to_string(),
            enabled: trigger.enabled,
        }
    }

    fn checked(&self) -> Result<Map<String, Value>, &'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Name the trigger.");
        }
        let source = self.source.trim();
        if source.is_empty() {
            return Err("Name the event source.");
        }
        let prompt = self.prompt_template.trim();
        if prompt.is_empty() {
            return Err("Write the prompt template.");
        }
        let cooldown: i64 = self
            .cooldown_seconds
            .replace(',', "")
            .trim()
            .parse()
            .map_err(|_| "Enter cooldown as a whole number of seconds.")?;
        if cooldown < 0 {
            return Err("Cooldown cannot be negative.");
        }
        let filter = self.event_filter.trim();
        let event_filter = if filter.is_empty() { "*" } else { filter };

        let mut body = Map::new();
        body.insert("name".into(), json!(name));
        body.insert("source".into(), json!(source));
        body.insert("eventFilter".into(), json!(event_filter));
        body.insert("promptTemplate".into(), json!(prompt));
        body.insert("trustLevel".into(), json!(self.trust_level.as_str()));
        body.insert("cooldownSeconds".into(), json!(cooldown));
        body.insert("enabled".into(), json!(self.enabled));
        Ok(body)
    }

    pub fn create_body(&self, target_bot_id: &str) -> Result<Value, &'static str> {
        let mut body = self.checked()?;
        body.insert("targetBotId".into(), json!(target_bot_id));
        Ok(Value::Object(body))
    }

    pub fn update_body(&self) -> Result<Value, &'static str> {
        self.checked().map(Value::Object)
    }
}

impl Default for TriggerDraft {
    fn default() -> Self {
        Self::new()
    }
}
