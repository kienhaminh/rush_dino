use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    AnyElement, App, Hsla, ImageSource, IntoElement as _, ParentElement as _, RenderImage,
    Styled as _, SvgRenderer, div, img, px, rgb,
};
use gpui_component::h_flex;
use serde_json::Value;

use crate::models::AgentSummary;
use crate::theme::{ActiveRushTheme as _, RADIUS_PILL};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotAvatarShape {
    Circle,
    Pebble,
    Squircle,
    Capsule,
    Triangle,
    Hexagon,
    Cloud,
    Droplet,
}

impl BotAvatarShape {
    pub const ALL: [Self; 8] = [
        Self::Circle,
        Self::Pebble,
        Self::Squircle,
        Self::Capsule,
        Self::Triangle,
        Self::Hexagon,
        Self::Cloud,
        Self::Droplet,
    ];

    pub fn from_str_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "circle" => Some(Self::Circle),
            "pebble" => Some(Self::Pebble),
            "squircle" => Some(Self::Squircle),
            "capsule" => Some(Self::Capsule),
            "triangle" => Some(Self::Triangle),
            "hexagon" => Some(Self::Hexagon),
            "cloud" => Some(Self::Cloud),
            "droplet" => Some(Self::Droplet),
            _ => None,
        }
    }

    /// Exact path + eye anchor transform of the shape.
    pub fn geometry(self) -> (&'static str, f32, f32, f32) {
        match self {
            Self::Circle => ("M32 6A26 26 0 1 1 31.99 6Z", 32.0, 31.0, 1.06),
            Self::Pebble => (
                "M33 10C48 9 58 19 57.5 33C57 47 46 56 31 55.5C16 55 6.5 46 6.5 33.5C6.5 20 18 11 33 10Z",
                32.0,
                31.0,
                1.11,
            ),
            Self::Squircle => (
                "M32 7C51.5 7 57 12.5 57 32C57 51.5 51.5 57 32 57C12.5 57 7 51.5 7 32C7 12.5 12.5 7 32 7Z",
                32.0,
                31.0,
                1.06,
            ),
            Self::Capsule => (
                "M32 5C42.5 5 50 12.5 50 23V41C50 51.5 42.5 59 32 59C21.5 59 14 51.5 14 41V23C14 12.5 21.5 5 32 5Z",
                32.0,
                27.0,
                0.89,
            ),
            Self::Triangle => (
                "M36.4 13.8L55.1 47.2Q59.5 55 50.5 55L13.5 55Q4.5 55 8.9 47.2L27.6 13.8Q32 6 36.4 13.8Z",
                32.0,
                39.0,
                0.94,
            ),
            Self::Hexagon => (
                "M37.2 7.5L51.1 15.5Q56.2 18.5 56.2 24.5L56.2 40.5Q56.2 46.5 51.1 49.5L37.2 57.5Q32 60.5 26.8 57.5L12.9 49.5Q7.8 46.5 7.8 40.5L7.8 24.5Q7.8 18.5 12.9 15.5L26.8 7.5Q32 4.5 37.2 7.5Z",
                32.0,
                31.5,
                1.06,
            ),
            Self::Cloud => (
                "M17 52C10 52 5 46.8 5 40.2C5 34 9.6 29 15.6 28.4C16.4 19.3 23.6 12 32.6 12C40.6 12 47.4 17.8 49 25.6C55 26.8 59 32 59 38.4C59 45.9 53.3 52 46 52Z",
                32.0,
                35.0,
                1.06,
            ),
            Self::Droplet => (
                "M28.6 9.4C30.4 7.2 33.6 7.2 35.4 9.4C42 17.4 52 30 52 40.5C52 51.5 43.2 59 32 59C20.8 59 12 51.5 12 40.5C12 30 22 17.4 28.6 9.4Z",
                32.0,
                41.0,
                0.94,
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BotAvatarExpression {
    Neutral,
    Attentive,
    Surprised,
    Excited,
    Happy,
    Laughing,
    Angry,
    Sad,
    Scared,
    Suspicious,
    Confused,
    Curious,
    Proud,
    Shy,
    Unimpressed,
    Sleepy,
    /// Tall, narrow eyes: heads-down work. A presence face only; never stored on a bot.
    Focused,
}

impl BotAvatarExpression {
    #[cfg(test)]
    pub const ALL: [Self; 17] = [
        Self::Neutral,
        Self::Attentive,
        Self::Surprised,
        Self::Excited,
        Self::Happy,
        Self::Laughing,
        Self::Angry,
        Self::Sad,
        Self::Scared,
        Self::Suspicious,
        Self::Confused,
        Self::Curious,
        Self::Proud,
        Self::Shy,
        Self::Unimpressed,
        Self::Sleepy,
        Self::Focused,
    ];

    pub const CALM: [Self; 6] = [
        Self::Neutral,
        Self::Attentive,
        Self::Happy,
        Self::Curious,
        Self::Proud,
        Self::Shy,
    ];

    pub fn from_str_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "neutral" => Some(Self::Neutral),
            "attentive" => Some(Self::Attentive),
            "surprised" => Some(Self::Surprised),
            "excited" => Some(Self::Excited),
            "happy" => Some(Self::Happy),
            "laughing" => Some(Self::Laughing),
            "angry" => Some(Self::Angry),
            "sad" => Some(Self::Sad),
            "scared" => Some(Self::Scared),
            "suspicious" => Some(Self::Suspicious),
            "confused" => Some(Self::Confused),
            "curious" => Some(Self::Curious),
            "proud" => Some(Self::Proud),
            "shy" => Some(Self::Shy),
            "unimpressed" => Some(Self::Unimpressed),
            "sleepy" => Some(Self::Sleepy),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotAvatarColorSpec {
    pub id: &'static str,
    pub hex: &'static str,
    pub top: &'static str,
    pub bottom: &'static str,
    pub eye: &'static str,
    pub rgb_u32: u32,
}

/// The 12 avatar gradient palettes.
pub const BOT_AVATAR_COLORS: [BotAvatarColorSpec; 12] = [
    BotAvatarColorSpec { id: "ink", hex: "#3a3e48", top: "#75787f", bottom: "#2a2d36", eye: "#f1ede4", rgb_u32: 0x3a3e48 },
    BotAvatarColorSpec { id: "brown", hex: "#a0714f", top: "#bc9c84", bottom: "#83583b", eye: "#fff7ea", rgb_u32: 0xa0714f },
    BotAvatarColorSpec { id: "red", hex: "#e5604f", top: "#ed9084", bottom: "#c9493e", eye: "#17191d", rgb_u32: 0xe5604f },
    BotAvatarColorSpec { id: "orange", hex: "#f08a3c", top: "#f4ad76", bottom: "#d37027", eye: "#17191d", rgb_u32: 0xf08a3c },
    BotAvatarColorSpec { id: "amber", hex: "#efb23a", top: "#f4c975", bottom: "#d19624", eye: "#17191d", rgb_u32: 0xefb23a },
    BotAvatarColorSpec { id: "green", hex: "#5bbf7a", top: "#8cd2a2", bottom: "#45a162", eye: "#17191d", rgb_u32: 0x5bbf7a },
    BotAvatarColorSpec { id: "turquoise", hex: "#2fb3a6", top: "#6dcac1", bottom: "#229288", eye: "#17191d", rgb_u32: 0x2fb3a6 },
    BotAvatarColorSpec { id: "blue", hex: "#4a9df0", top: "#80baf4", bottom: "#3481d3", eye: "#17191d", rgb_u32: 0x4a9df0 },
    BotAvatarColorSpec { id: "purple", hex: "#9a6cf0", top: "#b898f4", bottom: "#7e52d3", eye: "#17191d", rgb_u32: 0x9a6cf0 },
    BotAvatarColorSpec { id: "pink", hex: "#e86a9a", top: "#ef97b8", bottom: "#cb5180", eye: "#17191d", rgb_u32: 0xe86a9a },
    BotAvatarColorSpec { id: "grey", hex: "#8a94a3", top: "#adb4bf", bottom: "#717a89", eye: "#17191d", rgb_u32: 0x8a94a3 },
    BotAvatarColorSpec { id: "cream", hex: "#f1ede4", top: "#f5f2ec", bottom: "#d6cebd", eye: "#17191d", rgb_u32: 0xf1ede4 },
];

fn find_color_by_id(raw: &str) -> Option<&'static BotAvatarColorSpec> {
    let lower = raw.trim().to_ascii_lowercase();
    let alias = match lower.as_str() {
        "indigo" => "blue",
        "violet" => "purple",
        "rose" => "pink",
        "emerald" => "green",
        "slate" | "gray" => "grey",
        other => other,
    };
    BOT_AVATAR_COLORS.iter().find(|c| c.id == alias)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedBotAvatar {
    pub shape: BotAvatarShape,
    pub expression: BotAvatarExpression,
    pub color: &'static BotAvatarColorSpec,
}

/// FNV-1a 32-bit hash that picks a bot's default avatar from its seed.
pub fn hash_seed(input: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for unit in input.encode_utf16() {
        h ^= unit as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// Resolves a bot's avatar face identically to `resolveBotAvatar` in `botAvatarData.ts`.
pub fn resolve_bot_avatar(agent_id: &str, explicit: Option<&Value>) -> ResolvedBotAvatar {
    if agent_id == "main" {
        return ResolvedBotAvatar {
            shape: BotAvatarShape::Circle,
            expression: BotAvatarExpression::Happy,
            color: find_color_by_id("blue").expect("blue palette present"),
        };
    }

    let seed = hash_seed(if agent_id.is_empty() { "bot" } else { agent_id });

    let explicit_shape = explicit
        .and_then(|v| v.get("shape"))
        .and_then(Value::as_str)
        .and_then(BotAvatarShape::from_str_name);
    let shape = explicit_shape.unwrap_or_else(|| {
        BotAvatarShape::ALL[(seed as usize) % BotAvatarShape::ALL.len()]
    });

    let explicit_expr = explicit
        .and_then(|v| v.get("expression").or_else(|| v.get("mood")))
        .and_then(Value::as_str)
        .and_then(BotAvatarExpression::from_str_name);
    let expression = explicit_expr.unwrap_or_else(|| {
        BotAvatarExpression::CALM[((seed >> 4) as usize) % BotAvatarExpression::CALM.len()]
    });

    let explicit_color = explicit
        .and_then(|v| v.get("color"))
        .and_then(Value::as_str)
        .and_then(find_color_by_id);
    let color = explicit_color.unwrap_or_else(|| {
        &BOT_AVATAR_COLORS[((seed >> 8) as usize) % BOT_AVATAR_COLORS.len()]
    });

    ResolvedBotAvatar {
        shape,
        expression,
        color,
    }
}

fn push_eyes_svg(out: &mut String, expression: BotAvatarExpression, stroke: &str) {
    const Y: f32 = 31.0;
    const SIGNAL_FG: &str = "#ffffff";
    const DESTRUCTIVE: &str = "#ef4444";

    match expression {
        BotAvatarExpression::Happy => {
            let _ = write!(
                out,
                r#"<g stroke="{stroke}" stroke-width="2.8" stroke-linecap="round" fill="none"><path d="M19 {y1} Q23 {yq} 27 {y1}"/><path d="M37 {y1} Q41 {yq} 45 {y1}"/></g>"#,
                y1 = Y + 1.0,
                yq = Y - 5.0
            );
        }
        BotAvatarExpression::Laughing => {
            let _ = write!(
                out,
                r#"<g stroke="{stroke}" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round" fill="none"><path d="M18 {y2} L23 {ym} L28 {y2}"/><path d="M36 {y2} L41 {ym} L46 {y2}"/></g>"#,
                y2 = Y + 2.0,
                ym = Y - 4.0
            );
        }
        BotAvatarExpression::Sleepy => {
            let _ = write!(
                out,
                r#"<g stroke="{stroke}" stroke-width="2.6" stroke-linecap="round" fill="none"><path d="M19 {Y} Q23 {yp} 27 {Y}"/><path d="M37 {Y} Q41 {yp} 45 {Y}"/></g>"#,
                yp = Y + 5.0
            );
        }
        BotAvatarExpression::Angry => {
            let _ = write!(
                out,
                r#"<g><path d="M18 {y6} L27 {y2}" stroke="{stroke}" stroke-width="2.5" stroke-linecap="round"/><path d="M46 {y6} L37 {y2}" stroke="{stroke}" stroke-width="2.5" stroke-linecap="round"/><circle cx="23" cy="{yc}" r="2.7" fill="{stroke}"/><circle cx="41" cy="{yc}" r="2.7" fill="{stroke}"/></g>"#,
                y6 = Y - 6.0,
                y2 = Y - 2.0,
                yc = Y + 2.0
            );
        }
        BotAvatarExpression::Sad => {
            let _ = write!(
                out,
                r#"<g><path d="M18 {y2} L26 {y6}" stroke="{stroke}" stroke-width="2.3" stroke-linecap="round"/><path d="M46 {y2} L38 {y6}" stroke="{stroke}" stroke-width="2.3" stroke-linecap="round"/><circle cx="23" cy="{yc}" r="2.6" fill="{stroke}"/><circle cx="41" cy="{yc}" r="2.6" fill="{stroke}"/></g>"#,
                y2 = Y - 2.0,
                y6 = Y - 6.0,
                yc = Y + 2.0
            );
        }
        BotAvatarExpression::Surprised => {
            let _ = write!(
                out,
                r#"<g><circle cx="23" cy="{Y}" r="4.2" fill="none" stroke="{stroke}" stroke-width="2.2"/><circle cx="41" cy="{Y}" r="4.2" fill="none" stroke="{stroke}" stroke-width="2.2"/><circle cx="23" cy="{Y}" r="1.9" fill="{stroke}"/><circle cx="41" cy="{Y}" r="1.9" fill="{stroke}"/></g>"#
            );
        }
        BotAvatarExpression::Scared => {
            let _ = write!(
                out,
                r#"<g><circle cx="23" cy="{ym}" r="4.6" fill="none" stroke="{stroke}" stroke-width="2"/><circle cx="41" cy="{yp}" r="4.2" fill="none" stroke="{stroke}" stroke-width="2"/><circle cx="23" cy="{ym}" r="1.2" fill="{stroke}"/><circle cx="41" cy="{yp}" r="1.2" fill="{stroke}"/></g>"#,
                ym = Y - 1.0,
                yp = Y + 1.0
            );
        }
        BotAvatarExpression::Excited => {
            let _ = write!(
                out,
                r#"<g><circle cx="23" cy="{Y}" r="4.1" fill="{stroke}"/><circle cx="41" cy="{Y}" r="4.1" fill="{stroke}"/><circle cx="24.2" cy="{yh1}" r="1.3" fill="{SIGNAL_FG}" opacity="0.9"/><circle cx="42.2" cy="{yh1}" r="1.3" fill="{SIGNAL_FG}" opacity="0.9"/><circle cx="21.6" cy="{yh2}" r="0.7" fill="{SIGNAL_FG}" opacity="0.75"/><circle cx="39.6" cy="{yh2}" r="0.7" fill="{SIGNAL_FG}" opacity="0.75"/></g>"#,
                yh1 = Y - 1.4,
                yh2 = Y + 1.5
            );
        }
        BotAvatarExpression::Proud => {
            let _ = write!(
                out,
                r#"<g><path d="M18 {y4} Q23 {y7} 28 {y4}" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round" fill="none"/><path d="M36 {y4} Q41 {y7} 46 {y4}" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round" fill="none"/><path d="M19 {y1} Q23 {ym} 27 {y1}" stroke="{stroke}" stroke-width="2.8" stroke-linecap="round" fill="none"/><path d="M37 {y1} Q41 {ym} 45 {y1}" stroke="{stroke}" stroke-width="2.8" stroke-linecap="round" fill="none"/></g>"#,
                y4 = Y - 4.0,
                y7 = Y - 7.0,
                y1 = Y + 1.0,
                ym = Y - 1.5
            );
        }
        BotAvatarExpression::Suspicious => {
            let _ = write!(
                out,
                r#"<g><path d="M18 {y2} L27 {y1}" stroke="{stroke}" stroke-width="2.5" stroke-linecap="round"/><path d="M37 {y3} L46 {y5}" stroke="{stroke}" stroke-width="2.5" stroke-linecap="round"/><circle cx="24.5" cy="{yc}" r="2.2" fill="{stroke}"/><circle cx="42.5" cy="{yc}" r="2.2" fill="{stroke}"/></g>"#,
                y2 = Y - 2.0,
                y1 = Y - 1.0,
                y3 = Y - 3.0,
                y5 = Y - 5.0,
                yc = Y + 1.5
            );
        }
        BotAvatarExpression::Unimpressed => {
            let _ = write!(
                out,
                r#"<g><line x1="18" y1="{yl}" x2="28" y2="{yl}" stroke="{stroke}" stroke-width="2.6" stroke-linecap="round"/><line x1="36" y1="{yl}" x2="46" y2="{yl}" stroke="{stroke}" stroke-width="2.6" stroke-linecap="round"/><circle cx="23" cy="{yc}" r="2.2" fill="{stroke}"/><circle cx="41" cy="{yc}" r="2.2" fill="{stroke}"/></g>"#,
                yl = Y - 2.0,
                yc = Y + 1.0
            );
        }
        BotAvatarExpression::Confused => {
            let _ = write!(
                out,
                r#"<g><circle cx="23" cy="{y05}" r="2.5" fill="{stroke}"/><line x1="19" y1="{y45}" x2="27" y2="{y35}" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round"/><circle cx="41" cy="{ym1}" r="3.6" fill="{stroke}"/><path d="M36 {y65} Q41 {y9} 46 {y55}" stroke="{stroke}" stroke-width="2.1" stroke-linecap="round" fill="none"/></g>"#,
                y05 = Y + 0.5,
                y45 = Y - 4.5,
                y35 = Y - 3.5,
                ym1 = Y - 1.0,
                y65 = Y - 6.5,
                y9 = Y - 9.0,
                y55 = Y - 5.5
            );
        }
        BotAvatarExpression::Curious => {
            let _ = write!(
                out,
                r#"<g><circle cx="22.5" cy="{ym}" r="3.7" fill="{stroke}"/><circle cx="41.5" cy="{yp}" r="2.4" fill="{stroke}"/><path d="M18 {y65} Q22.5 {y85} 27 {y6}" stroke="{stroke}" stroke-width="2" stroke-linecap="round" fill="none"/></g>"#,
                ym = Y - 0.5,
                yp = Y + 1.0,
                y65 = Y - 6.5,
                y85 = Y - 8.5,
                y6 = Y - 6.0
            );
        }
        BotAvatarExpression::Shy => {
            let _ = write!(
                out,
                r#"<g><ellipse cx="23.5" cy="{Y}" rx="2.3" ry="2.9" fill="{stroke}"/><ellipse cx="40.5" cy="{Y}" rx="2.3" ry="2.9" fill="{stroke}"/><ellipse cx="17.5" cy="{yb}" rx="3.2" ry="1.9" fill="{DESTRUCTIVE}" opacity="0.35"/><ellipse cx="46.5" cy="{yb}" rx="3.2" ry="1.9" fill="{DESTRUCTIVE}" opacity="0.35"/></g>"#,
                yb = Y + 5.0
            );
        }
        BotAvatarExpression::Attentive => {
            let _ = write!(
                out,
                r#"<g><ellipse cx="23" cy="{Y}" rx="2.8" ry="3.8" fill="{stroke}"/><ellipse cx="41" cy="{Y}" rx="2.8" ry="3.8" fill="{stroke}"/><circle cx="24" cy="{yh}" r="1" fill="{SIGNAL_FG}" opacity="0.75"/><circle cx="42" cy="{yh}" r="1" fill="{SIGNAL_FG}" opacity="0.75"/></g>"#,
                yh = Y - 1.3
            );
        }
        BotAvatarExpression::Focused => {
            let _ = write!(
                out,
                r#"<g><ellipse cx="23" cy="{Y}" rx="2.2" ry="4.8" fill="{stroke}"/><ellipse cx="41" cy="{Y}" rx="2.2" ry="4.8" fill="{stroke}"/></g>"#
            );
        }
        BotAvatarExpression::Neutral => {
            let _ = write!(
                out,
                r#"<g><circle cx="23" cy="{Y}" r="3.1" fill="{stroke}"/><circle cx="41" cy="{Y}" r="3.1" fill="{stroke}"/></g>"#
            );
        }
    }
}

/// Each avatar in an overlapping stack covers this share of the one before it.
pub const STACK_OVERLAP_SHARE: f32 = 0.375;
/// The gap a stacked avatar cuts around its silhouette, as a share of its size.
pub const STACK_GAP_SHARE: f32 = 0.125;

/// A band of the surface colour that hugs an avatar's silhouette. Painted over the avatar
/// it overlaps, it reads as a gap shaped like the bot on top, not a disc behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AvatarCutout {
    /// Band width in the avatar's 64-unit viewBox, in hundredths.
    width_centi: u32,
    /// The surface behind the stack as `0xRRGGBB`.
    surface_rgb: u32,
}

impl AvatarCutout {
    /// A `gap_px` band for an avatar drawn at `size_px` on `surface`.
    pub fn new(gap_px: f32, size_px: f32, surface: Hsla) -> Self {
        let width = gap_px.max(0.0) * 64.0 / size_px.max(1.0);
        let rgb = surface.to_rgb();
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        Self {
            width_centi: (width * 100.0).round() as u32,
            surface_rgb: channel(rgb.r) << 16 | channel(rgb.g) << 8 | channel(rgb.b),
        }
    }

    fn width(self) -> f32 {
        self.width_centi as f32 / 100.0
    }
}

/// A presence avatar's pose: tilt in tenths of a degree around the centre, where the eyes
/// look (tenths of a unit in the 64-unit face), and a blink. Tenths let motion step finely
/// enough to read as smooth. Posed avatars are drawn on a canvas padded by [`POSE_PAD`] on
/// every side, so a tilted or spinning body never clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct AvatarPose {
    pub tilt_tenths: i16,
    pub eye_dx_tenths: i16,
    pub eye_dy_tenths: i16,
    pub blink: bool,
}

/// Padding (64-unit face units) around a posed avatar's face.
pub const POSE_PAD: f32 = 8.0;

#[cfg(test)]
/// Builds the full-color SVG document for a bot avatar. With a `cutout` the canvas grows by
/// the band on every side, so the body keeps its size and place.
pub fn build_bot_avatar_svg(
    resolved: &ResolvedBotAvatar,
    lit: bool,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
) -> String {
    build_avatar_svg(resolved, lit, is_dark, cutout, None, None)
}

fn build_avatar_svg(
    resolved: &ResolvedBotAvatar,
    lit: bool,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
    pose: Option<AvatarPose>,
    out_px: Option<f32>,
) -> String {
    let (d, cx, cy, scale) = resolved.shape.geometry();
    let mut svg = String::with_capacity(1000);
    let pad = match (cutout, pose) {
        (Some(cutout), _) => cutout.width(),
        (None, Some(_)) => POSE_PAD,
        (None, None) => 0.0,
    };
    let side = 64.0 + 2.0 * pad;
    let out = out_px.unwrap_or(side);
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{out}" height="{out}" viewBox="{o} {o} {side} {side}">"#,
        o = 0.0 - pad
    );
    if let Some(cutout) = cutout {
        // The near-clear wash gives the empty pixels the surface's colour, not black, so
        // GPUI's scaled-down sampling feathers the band into the surface instead of a grey
        // halo. At 1% of the surface's own colour it is invisible over that surface.
        let _ = write!(
            svg,
            r##"<rect x="{o}" y="{o}" width="{side}" height="{side}" fill="#{rgb:06x}" fill-opacity="0.01"/><path d="{d}" fill="#{rgb:06x}" stroke="#{rgb:06x}" stroke-width="{w}" stroke-linejoin="round"/>"##,
            o = 0.0 - pad,
            rgb = cutout.surface_rgb,
            w = 2.0 * pad
        );
    }

    if lit {
        let _ = write!(
            svg,
            r#"<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="14" y1="4" x2="50" y2="60"><stop offset="0" stop-color="{top}"/><stop offset="0.48" stop-color="{mid}"/><stop offset="1" stop-color="{bot}"/></linearGradient></defs>"#,
            top = resolved.color.top,
            mid = resolved.color.hex,
            bot = resolved.color.bottom
        );
    }

    let fill = if lit { "url(#g)" } else { resolved.color.hex };
    let stroke_attr = if resolved.color.id == "cream" {
        if is_dark {
            r##" stroke="#444444" stroke-width="1.5""##
        } else {
            r##" stroke="#D4D4D8" stroke-width="1.5""##
        }
    } else {
        ""
    };

    let pose = pose.unwrap_or_default();
    if pose.tilt_tenths != 0 {
        let _ = write!(
            svg,
            r#"<g transform="rotate({} 32 32)">"#,
            f32::from(pose.tilt_tenths) / 10.0
        );
    }
    let _ = write!(svg, r#"<path d="{d}" fill="{fill}"{stroke_attr}/>"#);
    let _ = write!(
        svg,
        r#"<g transform="translate({ex} {ey}) translate({cx} {cy}) scale({scale}) translate(-32 -31)">"#,
        ex = f32::from(pose.eye_dx_tenths) / 10.0,
        ey = f32::from(pose.eye_dy_tenths) / 10.0
    );
    if pose.blink {
        let _ = write!(
            svg,
            r#"<g stroke="{eye}" stroke-width="2.6" stroke-linecap="round"><path d="M19 31 L27 31"/><path d="M37 31 L45 31"/></g>"#,
            eye = resolved.color.eye
        );
    } else {
        push_eyes_svg(&mut svg, resolved.expression, resolved.color.eye);
    }
    svg.push_str("</g>");
    if pose.tilt_tenths != 0 {
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    svg
}

type AvatarCacheKey = (
    BotAvatarShape,
    BotAvatarExpression,
    &'static str,
    bool,
    bool,
    Option<AvatarCutout>,
    Option<AvatarPose>,
    Option<u16>,
);
static AVATAR_CACHE: OnceLock<Mutex<HashMap<AvatarCacheKey, Arc<RenderImage>>>> = OnceLock::new();

/// The side, in whole layout pixels, of an avatar image whose 64-unit face shows at `face_px`
/// on a canvas padded by `pad` face units. Images are drawn at exactly this side and rasterized
/// at twice it, so each image pixel lands on one Retina pixel: scaling a bigger raster down on
/// the GPU is what leaves jagged edges.
pub fn avatar_canvas_px(face_px: f32, pad: f32) -> f32 {
    (face_px * (64.0 + 2.0 * pad) / 64.0)
        .round()
        .clamp(4.0, 512.0)
}

/// A bot avatar whose face shows at `face_px`, rasterized at that size (see
/// [`avatar_canvas_px`]).
pub fn rasterize_bot_avatar(
    resolved: &ResolvedBotAvatar,
    lit: bool,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
    face_px: f32,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let canvas = avatar_canvas_px(face_px, cutout.map_or(0.0, AvatarCutout::width));
    rasterize_avatar(
        resolved,
        lit,
        is_dark,
        cutout,
        None,
        Some(canvas as u16),
        renderer,
    )
}

/// [`rasterize_bot_avatar`] in `pose`, on a canvas padded by [`POSE_PAD`], drawn at the size it
/// is shown (`size_px` is the face's side). Frames are cached per size, and drawing each at its
/// shown size keeps the many fine frames of a smooth motion small.
pub fn rasterize_posed_avatar(
    resolved: &ResolvedBotAvatar,
    lit: bool,
    is_dark: bool,
    pose: AvatarPose,
    size_px: f32,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let canvas = avatar_canvas_px(size_px, POSE_PAD);
    rasterize_avatar(
        resolved,
        lit,
        is_dark,
        None,
        Some(pose),
        Some(canvas as u16),
        renderer,
    )
}

fn rasterize_avatar(
    resolved: &ResolvedBotAvatar,
    lit: bool,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
    pose: Option<AvatarPose>,
    canvas_px: Option<u16>,
    renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
    let key = (
        resolved.shape,
        resolved.expression,
        resolved.color.id,
        lit,
        is_dark,
        cutout,
        pose,
        canvas_px,
    );
    let cache = AVATAR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return Some(cached.clone());
    }

    let svg = build_avatar_svg(
        resolved,
        lit,
        is_dark,
        cutout,
        pose,
        canvas_px.map(f32::from),
    );
    let rendered = renderer.render_single_frame(svg.as_bytes(), 2.0).ok()?;

    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, rendered.clone());
    }
    Some(rendered)
}

pub fn resolve_shown_avatar(agent: Option<&AgentSummary>, id_hint: &str) -> ResolvedBotAvatar {
    let id = agent.map(|a| a.id.as_str()).unwrap_or(id_hint);
    resolve_bot_avatar(id, agent.and_then(|a| a.avatar.as_ref()))
}

/// A bot's color carried outside its avatar (send button, name pill), so the operator sees
/// at a glance who they are talking to. `on_fill` is the palette's own eye color, chosen to
/// read on that fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotAccent {
    pub fill: Hsla,
    pub on_fill: Hsla,
}

pub fn bot_accent(agent: Option<&AgentSummary>, id_hint: &str) -> BotAccent {
    let color = resolve_shown_avatar(agent, id_hint).color;
    let eye = u32::from_str_radix(color.eye.trim_start_matches('#'), 16).unwrap_or(0x17191d);
    BotAccent {
        fill: crate::theme::hex(color.rgb_u32),
        on_fill: crate::theme::hex(eye),
    }
}

/// Renders one avatar of an overlapping stack. It takes `size_px` in layout; a band of
/// `surface` [`STACK_GAP_SHARE`] of its size wide hugs its silhouette and spills past that
/// box, cutting a bot-shaped gap into the avatar before it. Later siblings paint on top, so
/// overlap each one onto the previous by [`STACK_OVERLAP_SHARE`] of its size.
pub fn render_stacked_bot_avatar(
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size_px: f32,
    surface: Hsla,
    cx: &App,
) -> AnyElement {
    let resolved = resolve_shown_avatar(agent, id_hint);
    let gap = size_px * STACK_GAP_SHARE;
    let cutout = AvatarCutout::new(gap, size_px, surface);
    let lit = size_px > 20.0;
    let is_dark = cx.rush_theme().is_dark;

    match rasterize_bot_avatar(
        &resolved,
        lit,
        is_dark,
        Some(cutout),
        size_px,
        &cx.svg_renderer(),
    ) {
        Some(image) => img(ImageSource::Render(image))
            .size(px(avatar_canvas_px(size_px, cutout.width())))
            .m(px(
                -(avatar_canvas_px(size_px, cutout.width()) - size_px) / 2.0
            ))
            .flex_shrink_0()
            .into_any_element(),
        None => render_bot_avatar(agent, id_hint, size_px, cx),
    }
}

/// Renders a procedural expressive SVG bot avatar.
pub fn render_bot_avatar(
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size_px: f32,
    cx: &App,
) -> AnyElement {
    render_bot_avatar_as(agent, id_hint, size_px, None, cx)
}

/// [`render_bot_avatar`] wearing `expression` instead of the bot's own resting face, when given.
pub fn render_bot_avatar_as(
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size_px: f32,
    expression: Option<BotAvatarExpression>,
    cx: &App,
) -> AnyElement {
    let mut resolved = resolve_shown_avatar(agent, id_hint);
    if let Some(expression) = expression {
        resolved.expression = expression;
    }
    let lit = size_px > 20.0;
    let is_dark = cx.rush_theme().is_dark;

    if let Some(image) =
        rasterize_bot_avatar(&resolved, lit, is_dark, None, size_px, &cx.svg_renderer())
    {
        return img(ImageSource::Render(image))
            .size(px(avatar_canvas_px(size_px, 0.0)))
            .flex_shrink_0()
            .into_any_element();
    }

    // Minimal safe fallback if SVG rasterization ever fails.
    #[allow(clippy::disallowed_methods)] // Procedural bot avatar palette fallback.
    let fill: Hsla = rgb(resolved.color.rgb_u32).into();
    let eye_w = (size_px * 0.14).max(2.5);
    let eye_h = (size_px * 0.16).max(3.0);
    let gap = (size_px * 0.16).max(3.0);
    #[allow(clippy::disallowed_methods)] // Procedural bot avatar eye contrast fallback.
    let eye_color = Hsla::from(rgb(0x17191D));

    div()
        .size(px(size_px))
        .flex_shrink_0()
        .rounded(px(size_px / 2.0))
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .items_center()
                .gap(px(gap))
                .child(div().w(px(eye_w)).h(px(eye_h)).rounded(RADIUS_PILL).bg(eye_color))
                .child(div().w(px(eye_w)).h(px(eye_h)).rounded(RADIUS_PILL).bg(eye_color)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn main_always_resolves_to_happy_blue_circle() {
        let resolved = resolve_bot_avatar("main", Some(&json!({ "shape": "triangle", "color": "red" })));
        assert_eq!(resolved.shape, BotAvatarShape::Circle);
        assert_eq!(resolved.expression, BotAvatarExpression::Happy);
        assert_eq!(resolved.color.id, "blue");
    }

    #[test]
    fn every_palette_accent_parses_its_own_contrast_color() {
        for color in BOT_AVATAR_COLORS {
            assert!(u32::from_str_radix(color.eye.trim_start_matches('#'), 16).is_ok(), "{}", color.id);
        }
        let main = bot_accent(None, "main");
        assert_eq!(main.fill, crate::theme::hex(0x4a9df0));
    }

    #[test]
    fn the_seed_matches_the_server_default_avatar_hash() {
        // Pinned in crates/agent `template.rs` too: new bots get their stored avatar from it.
        assert_eq!(hash_seed("architect"), 172_442_964);
    }

    #[test]
    fn peer_bots_resolve_deterministically_with_varied_shapes() {
        let a = resolve_bot_avatar("architect", None);
        let b = resolve_bot_avatar("builder", None);
        let r = resolve_bot_avatar("reviewer", None);
        assert_eq!(a, resolve_bot_avatar("architect", None));
        assert!(
            a.shape != b.shape || b.shape != r.shape || a.color.id != b.color.id,
            "deterministic seeds should differentiate bots"
        );
    }

    #[test]
    fn all_shapes_and_expressions_rasterize_cleanly() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for shape in BotAvatarShape::ALL {
            for expression in BotAvatarExpression::ALL {
                let resolved = ResolvedBotAvatar {
                    shape,
                    expression,
                    color: &BOT_AVATAR_COLORS[7],
                };
                let image = rasterize_bot_avatar(&resolved, true, true, None, 64.0, &renderer)
                    .unwrap_or_else(|| panic!("failed for {shape:?} / {expression:?}"));
                let size = image.size(0);
                assert!(
                    i32::from(size.width) > 0 && i32::from(size.height) > 0,
                    "zero-sized avatar {shape:?} / {expression:?}"
                );
            }
        }
    }

    fn stacked_cutout(size_px: f32) -> AvatarCutout {
        AvatarCutout::new(size_px * STACK_GAP_SHARE, size_px, crate::theme::hex(0x1a2b3c))
    }

    #[test]
    fn a_stacked_avatar_cuts_a_gap_shaped_like_itself() {
        let resolved = resolve_bot_avatar("reviewer", None);
        let (body, ..) = resolved.shape.geometry();
        // 16px avatar, 2px gap: 8 units of the 64-unit face on every side.
        let svg = build_bot_avatar_svg(&resolved, false, true, Some(stacked_cutout(16.0)));

        assert!(svg.contains(r#"viewBox="-8 -8 80 80""#), "{svg}");
        assert!(
            svg.contains(r##"<rect x="-8" y="-8" width="80" height="80" fill="#1a2b3c" fill-opacity="0.01"/>"##),
            "empty pixels carry the surface colour so the band's edge has no halo: {svg}"
        );
        let band = format!(
            r##"<path d="{body}" fill="#1a2b3c" stroke="#1a2b3c" stroke-width="16" stroke-linejoin="round"/>"##
        );
        let band_at = svg.find(&band).expect("band traces the body's own outline");
        let body_at = svg.rfind(&format!(r#"<path d="{body}""#)).expect("body");
        assert!(band_at < body_at, "the band sits under the body");
    }

    #[test]
    fn a_posed_avatar_tilts_on_a_padded_canvas_and_can_blink() {
        let resolved = resolve_bot_avatar("reviewer", None);
        let pose = AvatarPose { tilt_tenths: 300, eye_dx_tenths: 20, eye_dy_tenths: -10, blink: true };
        let svg = build_avatar_svg(&resolved, true, true, None, Some(pose), Some(45.0));
        assert!(svg.contains(r#"width="45" height="45""#), "drawn at its shown size: {svg}");
        assert!(svg.contains(r#"viewBox="-8 -8 80 80""#), "{svg}");
        assert!(svg.contains(r#"rotate(30 32 32)"#), "{svg}");
        assert!(svg.contains("translate(2 -1)"), "{svg}");
        assert!(svg.contains(r#"<path d="M19 31 L27 31"/>"#), "blinking eyes are lines: {svg}");

        let renderer = SvgRenderer::new(Arc::new(()));
        assert!(rasterize_posed_avatar(&resolved, true, true, pose, 36.0, &renderer).is_some());
    }

    #[test]
    fn a_plain_avatar_keeps_its_bare_face() {
        let resolved = resolve_bot_avatar("reviewer", None);
        let svg = build_bot_avatar_svg(&resolved, false, true, None);
        assert!(svg.contains(r#"viewBox="0 0 64 64""#), "{svg}");
        assert!(!svg.contains("#1a2b3c"));
    }

    #[test]
    fn the_cutout_grows_the_image_by_the_band_on_each_side() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let resolved = resolve_bot_avatar("builder", None);
        let plain = rasterize_bot_avatar(&resolved, false, true, None, 64.0, &renderer).expect("plain");
        let cut = rasterize_bot_avatar(&resolved, false, true, Some(stacked_cutout(16.0)), 64.0, &renderer)
            .expect("cut");
        // The face is 64 units; the cut one adds 8 on each side, so it is 80/64 as wide.
        let plain_w = i32::from(plain.size(0).width);
        assert!(plain_w > 0);
        assert_eq!(i32::from(cut.size(0).width) * 64, plain_w * 80);
    }
}
