use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

/// Supported procedural avatar shapes matching the GrokBot avatar system.
pub const BOT_AVATAR_SHAPES: [&str; 8] = [
    "circle", "pebble", "squircle", "capsule", "triangle", "hexagon", "cloud", "droplet",
];

/// Supported procedural avatar facial expressions.
pub const BOT_AVATAR_EXPRESSIONS: [&str; 16] = [
    "neutral",
    "attentive",
    "surprised",
    "excited",
    "happy",
    "laughing",
    "angry",
    "sad",
    "scared",
    "suspicious",
    "confused",
    "curious",
    "proud",
    "shy",
    "unimpressed",
    "sleepy",
];

/// Supported avatar palette colors.
pub const BOT_AVATAR_COLORS: [&str; 12] = [
    "ink",
    "brown",
    "red",
    "orange",
    "amber",
    "green",
    "turquoise",
    "blue",
    "purple",
    "pink",
    "grey",
    "cream",
];

/// Procedural face configuration stored per bot in `bots.avatar_json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BotAvatarSpec {
    pub shape: String,
    pub expression: String,
    pub color: String,
}

pub fn validate_avatar(spec: &BotAvatarSpec) -> Result<BotAvatarSpec> {
    let shape = spec.shape.trim().to_ascii_lowercase();
    let expression = spec.expression.trim().to_ascii_lowercase();
    let color = spec.color.trim().to_ascii_lowercase();
    if !BOT_AVATAR_SHAPES.contains(&shape.as_str()) {
        return Err(AppError::Validation(format!(
            "invalid avatar shape: {}",
            spec.shape
        )));
    }
    if !BOT_AVATAR_EXPRESSIONS.contains(&expression.as_str()) {
        return Err(AppError::Validation(format!(
            "invalid avatar expression: {}",
            spec.expression
        )));
    }
    if !BOT_AVATAR_COLORS.contains(&color.as_str()) {
        return Err(AppError::Validation(format!(
            "invalid avatar color: {}",
            spec.color
        )));
    }
    Ok(BotAvatarSpec {
        shape,
        expression,
        color,
    })
}

/// Database ID of the seeded primary bot (`Dino`).
pub const MAIN_BOT_ID: &str = "main";

/// Default template for the primary bot when `bots` has not been seeded (e.g. isolated unit tests).
pub fn default_main_template() -> AgentTemplate {
    AgentTemplate {
        name: MAIN_BOT_ID.to_owned(),
        display_name: Some("Dino".to_owned()),
        description: "Primary workspace bot".to_owned(),
        system_prompt: "You are Dino, a concise, capable local-first AI assistant.".to_owned(),
        rules: Some(
            "Coordinate with peer bots when specialist work helps. Keep replies direct, verified, and in the user's language."
                .to_owned(),
        ),
        icon: Some("🦕".to_owned()),
        tools: None,
        skills: None,
        color: None,
        avatar: None,
        profile_id: None,
        model: None,
        model_tier: None,
        effort: None,
        inbox_enabled: true,
        claim_tags: None,
        temperament: None,
        owns: None,
        anti_jobs: None,
        oversight: Some(OversightLevel::HandOver),
        proof_requirements: None,
        space_owner: None,
        space_id: None,
        space_lead: false,
        sandbox_policy: None,
    }
}

fn default_inbox_enabled() -> bool {
    true
}

/// A bot's behavioral autonomy tier, bounded by and never widening the install-wide Security level.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OversightLevel {
    HandOver,
    #[default]
    Review,
    Approve,
}

impl OversightLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HandOver => "hand_over",
            Self::Review => "review",
            Self::Approve => "approve",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hand_over" | "hand-over" => Some(Self::HandOver),
            "review" => Some(Self::Review),
            "approve" => Some(Self::Approve),
            _ => None,
        }
    }

    pub fn strictness_rank(self) -> u8 {
        match self {
            Self::HandOver => 0,
            Self::Review => 1,
            Self::Approve => 2,
        }
    }

    pub fn is_stricter_or_equal(self, baseline: Self) -> bool {
        self.strictness_rank() >= baseline.strictness_rank()
    }

    /// Tighten-only combination: returns the stricter of `baseline` and `requested`.
    pub fn effective(baseline: Option<Self>, requested: Option<Self>) -> Option<Self> {
        match (baseline, requested) {
            (Some(base), Some(req)) if req.is_stricter_or_equal(base) => Some(req),
            (Some(base), Some(_)) | (Some(base), None) => Some(base),
            (None, Some(req)) => Some(req),
            (None, None) => None,
        }
    }
}

/// Represents a named bot definition stored in SQLite (`bots` table).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentTemplate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub description: String,
    pub system_prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    pub icon: Option<String>,
    /// Informational list of tools available to this bot (e.g. "shell,web_search").
    #[serde(default)]
    pub tools: Option<String>,
    /// Informational list of skills available to this bot (e.g. "writing").
    #[serde(default)]
    pub skills: Option<String>,
    /// UI hint — a hex color or named color string for the bot's visual identity.
    #[serde(default)]
    pub color: Option<String>,
    /// Procedural GrokBot face settings (shape, expression, color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<BotAvatarSpec>,
    /// Optional provider profile identifier for pinned model execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// Optional model identifier (e.g. "gpt-6.2-sol", "claude-opus-5-5").
    #[serde(default)]
    pub model: Option<String>,
    /// Capability tier: "fast", "balanced" or "deep".
    #[serde(default)]
    pub model_tier: Option<String>,
    /// Reasoning effort level (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `adaptive`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<rushdino_providers::types::ThinkingLevel>,
    /// Whether this bot auto-consumes inbox messages (defaults to true).
    #[serde(default = "default_inbox_enabled")]
    pub inbox_enabled: bool,
    /// Informational list of claim tags.
    #[serde(default)]
    pub claim_tags: Option<String>,
    /// Permanent personality trait(s).
    #[serde(default)]
    pub temperament: Option<String>,
    /// What this bot owns (deliverables and definition of done).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversight: Option<OversightLevel>,
    /// Required proof of work before reporting completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
    /// Space id that owns this bot while that Space is enabled; `None` for DB-managed bots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    /// Optional Space id this bot belongs to in SQLite `bots`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// True when this bot is the designated Lead for its Space.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub space_lead: bool,
    /// Optional sandbox policy loaded from `{agents_dir}/{name}/sandbox.yaml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<rushdino_security::policy::types::SandboxPolicy>,
}
