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

/// Resting faces a bot gets by default (the desktop's `BotAvatarExpression::CALM`, same order).
const CALM_EXPRESSIONS: [&str; 6] = ["neutral", "attentive", "happy", "curious", "proud", "shy"];

/// FNV-1a over UTF-16 units: the same seed the desktop uses to draw a bot without an avatar.
fn avatar_seed(id: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for unit in if id.is_empty() { "bot" } else { id }.encode_utf16() {
        h ^= u32::from(unit);
        h = h.wrapping_mul(16_777_619);
    }
    h
}

/// The stored avatar color, falling back to blue for Dino or the peer's hashed color.
pub fn shown_avatar_color(id: &str, avatar: Option<&BotAvatarSpec>) -> &'static str {
    if let Some(color) = avatar.and_then(|a| {
        let wanted = a.color.trim().to_ascii_lowercase();
        BOT_AVATAR_COLORS.iter().find(|c| **c == wanted)
    }) {
        return color;
    }
    if id == MAIN_BOT_ID {
        return "blue";
    }
    BOT_AVATAR_COLORS[((avatar_seed(id) >> 8) as usize) % BOT_AVATAR_COLORS.len()]
}

/// A new bot's avatar: the shape and face its id hashes to, and the first palette color no
/// other bot shows, starting from its hashed one, so the roster stays easy to tell apart.
/// When all colors are taken it keeps the hashed one.
pub fn default_avatar_for_new_bot(id: &str, taken: &[&str]) -> BotAvatarSpec {
    let seed = avatar_seed(id);
    let start = ((seed >> 8) as usize) % BOT_AVATAR_COLORS.len();
    let color = (0..BOT_AVATAR_COLORS.len())
        .map(|step| BOT_AVATAR_COLORS[(start + step) % BOT_AVATAR_COLORS.len()])
        .find(|c| !taken.contains(c))
        .unwrap_or(BOT_AVATAR_COLORS[start]);
    BotAvatarSpec {
        shape: BOT_AVATAR_SHAPES[(seed as usize) % BOT_AVATAR_SHAPES.len()].to_owned(),
        expression: CALM_EXPRESSIONS[((seed >> 4) as usize) % CALM_EXPRESSIONS.len()].to_owned(),
        color: color.to_owned(),
    }
}

/// One-time fix for bots saved before new bots got a stored avatar: when any peer bot still
/// has none, every peer gets one and shared colors are spread out. Each bot keeps its shape
/// and face; the first bot (by id) to show a color keeps it, later ones move to a free color.
/// Returns the bots to save; empty once every peer has an avatar, so it runs once.
pub fn spread_peer_avatar_colors(bots: &[(String, Option<BotAvatarSpec>)]) -> Vec<(String, BotAvatarSpec)> {
    let peers: Vec<&(String, Option<BotAvatarSpec>)> =
        bots.iter().filter(|(id, _)| id != MAIN_BOT_ID).collect();
    if peers.iter().all(|(_, avatar)| avatar.is_some()) {
        return Vec::new();
    }
    let main_avatar = bots.iter().find(|(id, _)| id == MAIN_BOT_ID).and_then(|(_, a)| a.as_ref());
    let mut taken = vec![shown_avatar_color(MAIN_BOT_ID, main_avatar)];
    let mut changed = Vec::new();
    // Stored avatars claim their colors first, so a color someone picked wins over a hashed one.
    let (stored, bare): (Vec<_>, Vec<_>) = peers.into_iter().partition(|(_, a)| a.is_some());
    for (id, avatar) in stored.into_iter().chain(bare) {
        let color = shown_avatar_color(id, avatar.as_ref());
        if avatar.is_some() && !taken.contains(&color) {
            taken.push(color);
            continue;
        }
        let hashed = default_avatar_for_new_bot(id, &[]);
        let mut spec = avatar.clone().unwrap_or(hashed);
        let picked = default_avatar_for_new_bot(id, &taken).color;
        // Keep the bot's own color while it is free; otherwise the next free one.
        spec.color = if taken.contains(&color) { picked } else { color.to_owned() };
        if let Some(c) = BOT_AVATAR_COLORS.iter().find(|c| **c == spec.color) {
            taken.push(c);
        }
        changed.push((id.clone(), spec));
    }
    changed
}

/// Procedural face configuration stored per bot in `bots.avatar_json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, schemars::JsonSchema)]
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
        space_owner: None,
        space_id: None,
        space_lead: false,
    }
}

fn default_inbox_enabled() -> bool {
    true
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
    /// Space id that owns this bot while that Space is enabled; `None` for DB-managed bots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    /// Optional Space id this bot belongs to in SQLite `bots`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// True when this bot is the designated Lead for its Space.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub space_lead: bool,
}

#[cfg(test)]
mod avatar_default_tests {
    use super::*;

    fn spec(color: &str) -> Option<BotAvatarSpec> {
        Some(BotAvatarSpec {
            shape: "cloud".to_owned(),
            expression: "shy".to_owned(),
            color: color.to_owned(),
        })
    }

    #[test]
    fn existing_bots_get_stored_avatars_with_distinct_colors_once() {
        let bots: Vec<(String, Option<BotAvatarSpec>)> = vec![
            ("main".to_owned(), spec("green")),
            ("alpha".to_owned(), spec("red")),
            ("beta".to_owned(), spec("red")),
            ("gamma".to_owned(), spec("green")),
            ("delta".to_owned(), None),
            ("epsilon".to_owned(), None),
        ];
        let changed = spread_peer_avatar_colors(&bots);
        let ids: Vec<&str> = changed.iter().map(|(id, _)| id.as_str()).collect();
        assert!(!ids.contains(&"alpha"), "the first bot with a stored color keeps it");
        assert!(!ids.contains(&"main"));
        let beta = &changed.iter().find(|(id, _)| id == "beta").unwrap().1;
        assert_ne!(beta.color, "red");
        assert_eq!((beta.shape.as_str(), beta.expression.as_str()), ("cloud", "shy"));
        let gamma = &changed.iter().find(|(id, _)| id == "gamma").unwrap().1;
        assert_ne!(gamma.color, "green", "Dino already uses green");

        let mut seen = vec!["green", "red"];
        for (id, avatar) in &changed {
            assert!(validate_avatar(avatar).is_ok(), "{id}");
            assert!(!seen.contains(&avatar.color.as_str()), "{id} reused {}", avatar.color);
            seen.push(avatar.color.as_str());
        }
        let delta = &changed.iter().find(|(id, _)| id == "delta").unwrap().1;
        let hashed = default_avatar_for_new_bot("delta", &[]);
        assert_eq!((&delta.shape, &delta.expression), (&hashed.shape, &hashed.expression));

        // Saved back, nothing is left to fix: later deliberate choices are never touched.
        let after: Vec<(String, Option<BotAvatarSpec>)> = bots
            .iter()
            .map(|(id, a)| {
                let fixed = changed.iter().find(|(c, _)| c == id).map(|(_, s)| s.clone());
                (id.clone(), fixed.or_else(|| a.clone()))
            })
            .collect();
        let main_bare = after.iter().filter(|(id, a)| id != "main" && a.is_none()).count();
        assert_eq!(main_bare, 0);
        assert!(spread_peer_avatar_colors(&after).is_empty());
    }

    #[test]
    fn the_seed_matches_the_desktop_hash() {
        // Pinned in crates/desktop `avatar.rs` too: both sides must draw the same default face.
        assert_eq!(avatar_seed("architect"), 172_442_964);
    }

    #[test]
    fn a_free_hashed_color_is_kept_so_the_bot_looks_as_it_did() {
        let spec = default_avatar_for_new_bot("architect", &[]);
        assert_eq!(spec.color, shown_avatar_color("architect", None));
        assert!(validate_avatar(&spec).is_ok());
    }

    #[test]
    fn a_taken_color_moves_to_the_next_free_one_and_a_full_palette_keeps_the_hash() {
        let hashed = shown_avatar_color("architect", None);
        let spec = default_avatar_for_new_bot("architect", &[hashed]);
        assert_ne!(spec.color, hashed);
        assert_eq!(default_avatar_for_new_bot("architect", &BOT_AVATAR_COLORS).color, hashed);
    }
}
