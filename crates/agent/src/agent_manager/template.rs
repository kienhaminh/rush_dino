use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

/// Supported procedural avatar shapes matching the GrokBot avatar system.
pub const BOT_AVATAR_SHAPES: [&str; 16] = [
    "circle",
    "pebble",
    "squircle",
    "capsule",
    "triangle",
    "hexagon",
    "cloud",
    "droplet",
    "spinosaurus",
    "dilophosaurus",
    "pachycephalosaurus",
    "styracosaurus",
    "oviraptor",
    "amargasaurus",
    "therizinosaurus",
    "corythosaurus",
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
pub const BOT_AVATAR_COLORS: [&str; 16] = [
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
    "lime",
    "sky",
    "plum",
    "coral",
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
    if id == MAIN_BOT_SLUG {
        return "blue";
    }
    BOT_AVATAR_COLORS[((avatar_seed(id) >> 8) as usize) % 12]
}

/// The historical default, used for missing avatars and the one-time color migration.
pub fn default_avatar_for_new_bot(id: &str, taken: &[&str]) -> BotAvatarSpec {
    let seed = avatar_seed(id);
    let start = ((seed >> 8) as usize) % 12;
    let color = (0..12)
        .map(|step| BOT_AVATAR_COLORS[(start + step) % 12])
        .find(|c| !taken.contains(c))
        .unwrap_or(BOT_AVATAR_COLORS[start]);
    BotAvatarSpec {
        shape: BOT_AVATAR_SHAPES[(seed as usize) % 8].to_owned(),
        expression: CALM_EXPRESSIONS[((seed >> 4) as usize) % CALM_EXPRESSIONS.len()].to_owned(),
        color: color.to_owned(),
    }
}

/// Allocate an unused shape/color pair, balancing colors and shapes. Ties are
/// resolved from the bot's seed, independently of roster iteration order.
pub fn default_avatar_for_roster(
    id: &str,
    roster: &[(&str, Option<&BotAvatarSpec>)],
) -> BotAvatarSpec {
    let mut pairs = [[0usize; 16]; 16];
    let mut shapes = [0usize; 16];
    let mut colors = [0usize; 16];
    for &(other_id, avatar) in roster {
        let fallback = if other_id == MAIN_BOT_SLUG {
            BotAvatarSpec {
                shape: "circle".into(),
                expression: "happy".into(),
                color: "blue".into(),
            }
        } else {
            default_avatar_for_new_bot(other_id, &[])
        };
        let avatar = avatar.unwrap_or(&fallback);
        let shape = BOT_AVATAR_SHAPES
            .iter()
            .position(|s| s.eq_ignore_ascii_case(avatar.shape.trim()))
            .unwrap_or_else(|| {
                BOT_AVATAR_SHAPES
                    .iter()
                    .position(|s| *s == fallback.shape)
                    .unwrap()
            });
        let color = BOT_AVATAR_COLORS
            .iter()
            .position(|c| c.eq_ignore_ascii_case(avatar.color.trim()))
            .unwrap_or_else(|| {
                BOT_AVATAR_COLORS
                    .iter()
                    .position(|c| *c == fallback.color)
                    .unwrap()
            });
        pairs[shape][color] += 1;
        shapes[shape] += 1;
        colors[color] += 1;
    }
    let seed = avatar_seed(id);
    let shape_start = seed as usize % 16;
    let color_start = (seed >> 8) as usize % 16;
    let mut best = (usize::MAX, usize::MAX, usize::MAX, usize::MAX, usize::MAX);
    let mut selected = (0, 0);
    for shape_step in 0..16 {
        let shape = (shape_start + shape_step) % 16;
        for color_step in 0..16 {
            let color = (color_start + color_step) % 16;
            let score = (
                pairs[shape][color],
                colors[color],
                shapes[shape],
                shape_step,
                color_step,
            );
            if score < best {
                best = score;
                selected = (shape, color);
            }
        }
    }
    BotAvatarSpec {
        shape: BOT_AVATAR_SHAPES[selected.0].to_owned(),
        expression: CALM_EXPRESSIONS[((seed >> 4) as usize) % CALM_EXPRESSIONS.len()].to_owned(),
        color: BOT_AVATAR_COLORS[selected.1].to_owned(),
    }
}

/// One-time fix for bots saved before new bots got a stored avatar: when any peer bot still
/// has none, every peer gets one and shared colors are spread out. Each bot keeps its shape
/// and face; the first bot (by id) to show a color keeps it, later ones move to a free color.
/// Returns the bots to save; empty once every peer has an avatar, so it runs once.
pub fn spread_peer_avatar_colors(
    bots: &[(String, Option<BotAvatarSpec>)],
) -> Vec<(String, BotAvatarSpec)> {
    let peers: Vec<&(String, Option<BotAvatarSpec>)> =
        bots.iter().filter(|(id, _)| id != MAIN_BOT_SLUG).collect();
    if peers.iter().all(|(_, avatar)| avatar.is_some()) {
        return Vec::new();
    }
    let main_avatar = bots
        .iter()
        .find(|(id, _)| id == MAIN_BOT_SLUG)
        .and_then(|(_, a)| a.as_ref());
    let mut taken = vec![shown_avatar_color(MAIN_BOT_SLUG, main_avatar)];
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
        spec.color = if taken.contains(&color) {
            picked
        } else {
            color.to_owned()
        };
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

/// Reserved address for the primary bot. Resolve it before recording activity.
pub const MAIN_BOT_SLUG: &str = "main";

/// Default template for the primary bot when `bots` has not been seeded (e.g. isolated unit tests).
pub fn default_main_template() -> AgentTemplate {
    AgentTemplate {
        id: MAIN_BOT_SLUG.to_owned(),
        slug: "main".to_owned(),
        is_main: true,
        display_name: Some("Dino".to_owned()),
        description: "Primary workspace bot".to_owned(),
        system_prompt: crate::system_prompt::MAIN_PERSONALITY.to_owned(),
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
    }
}

fn default_inbox_enabled() -> bool {
    true
}

/// Represents a named bot definition stored in SQLite (`bots` table).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentTemplate {
    /// Immutable bot UUID used for storage and routing.
    pub id: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub description: String,
    pub system_prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    pub icon: Option<String>,
    /// Legacy database column; ignored by normal bot turns.
    #[serde(default, skip_serializing)]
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
}

impl AgentTemplate {
    /// Name for people and conversation titles. Routing always uses `id`.
    pub fn label(&self) -> String {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| crate::humanize_agent_name(&self.slug))
    }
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
        assert!(
            !ids.contains(&"alpha"),
            "the first bot with a stored color keeps it"
        );
        assert!(!ids.contains(&"main"));
        let beta = &changed.iter().find(|(id, _)| id == "beta").unwrap().1;
        assert_ne!(beta.color, "red");
        assert_eq!(
            (beta.shape.as_str(), beta.expression.as_str()),
            ("cloud", "shy")
        );
        let gamma = &changed.iter().find(|(id, _)| id == "gamma").unwrap().1;
        assert_ne!(gamma.color, "green", "Dino already uses green");

        let mut seen = vec!["green", "red"];
        for (id, avatar) in &changed {
            assert!(validate_avatar(avatar).is_ok(), "{id}");
            assert!(
                !seen.contains(&avatar.color.as_str()),
                "{id} reused {}",
                avatar.color
            );
            seen.push(avatar.color.as_str());
        }
        let delta = &changed.iter().find(|(id, _)| id == "delta").unwrap().1;
        let hashed = default_avatar_for_new_bot("delta", &[]);
        assert_eq!(
            (&delta.shape, &delta.expression),
            (&hashed.shape, &hashed.expression)
        );

        // Saved back, nothing is left to fix: later deliberate choices are never touched.
        let after: Vec<(String, Option<BotAvatarSpec>)> = bots
            .iter()
            .map(|(id, a)| {
                let fixed = changed
                    .iter()
                    .find(|(c, _)| c == id)
                    .map(|(_, s)| s.clone());
                (id.clone(), fixed.or_else(|| a.clone()))
            })
            .collect();
        let main_bare = after
            .iter()
            .filter(|(id, a)| id != "main" && a.is_none())
            .count();
        assert_eq!(main_bare, 0);
        assert!(spread_peer_avatar_colors(&after).is_empty());
    }

    #[test]
    fn the_seed_matches_the_desktop_hash() {
        // Pinned in crates/desktop `avatar.rs` too: both sides must draw the same default face.
        assert_eq!(avatar_seed("architect"), 172_442_964);
    }

    #[test]
    fn legacy_fallback_keeps_original_hash_and_palette() {
        let legacy = default_avatar_for_new_bot("architect", &[]);
        assert_eq!(legacy.color, shown_avatar_color("architect", None));
        assert_eq!(legacy.shape, "triangle");
        assert_eq!(legacy.color, "pink");
    }

    #[test]
    fn allocation_stays_unique_and_balanced_through_capacity() {
        use std::collections::HashSet;
        let mut bots: Vec<(String, BotAvatarSpec)> = Vec::new();
        for i in 0..257 {
            let roster: Vec<_> = bots
                .iter()
                .map(|(id, avatar)| (id.as_str(), Some(avatar)))
                .collect();
            let avatar = default_avatar_for_roster(&format!("bot-{i}"), &roster);
            assert_eq!(
                avatar,
                default_avatar_for_roster(&format!("bot-{i}"), &roster)
            );
            if i < 256 {
                assert!(!bots
                    .iter()
                    .any(|(_, a)| a.shape == avatar.shape && a.color == avatar.color));
            }
            bots.push((format!("bot-{i}"), avatar));
            if [16, 100, 200, 256].contains(&(i + 1)) {
                let unique: HashSet<_> = bots.iter().map(|(_, a)| (&a.shape, &a.color)).collect();
                assert_eq!(unique.len(), i + 1);
                for dimension in [&BOT_AVATAR_SHAPES, &BOT_AVATAR_COLORS] {
                    let counts: Vec<_> = dimension
                        .iter()
                        .map(|value| {
                            bots.iter()
                                .filter(|(_, a)| &a.shape == value || &a.color == value)
                                .count()
                        })
                        .collect();
                    assert!(counts.iter().max().unwrap() - counts.iter().min().unwrap() <= 1);
                }
            }
        }
        assert_eq!(bots.len(), 257);
    }
}
