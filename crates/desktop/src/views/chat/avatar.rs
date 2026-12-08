use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    AnyElement, App, Hsla, ImageCacheError, Img, IntoElement as _, ParentElement as _, RenderImage,
    Styled as _, StyledImage as _, SvgRenderer, SvgSize, Transformation, Window, div, img, px,
};
use gpui_component::h_flex;
use serde_json::Value;

use crate::models::AgentSummary;
use crate::theme::{
    ActiveRushTheme as _, AvatarPaint, BOT_AVATAR_COLORS, BotAvatarColorSpec, RADIUS_PILL, hex,
};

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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Pebble => "pebble",
            Self::Squircle => "squircle",
            Self::Capsule => "capsule",
            Self::Triangle => "triangle",
            Self::Hexagon => "hexagon",
            Self::Cloud => "cloud",
            Self::Droplet => "droplet",
        }
    }

    pub fn from_str_name(raw: &str) -> Option<Self> {
        let name = raw.trim();
        Self::ALL
            .into_iter()
            .find(|&value| value.as_str().eq_ignore_ascii_case(name))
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
                41.5,
                0.89,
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
                36.0,
                1.00,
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

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Attentive => "attentive",
            Self::Surprised => "surprised",
            Self::Excited => "excited",
            Self::Happy => "happy",
            Self::Laughing => "laughing",
            Self::Angry => "angry",
            Self::Sad => "sad",
            Self::Scared => "scared",
            Self::Suspicious => "suspicious",
            Self::Confused => "confused",
            Self::Curious => "curious",
            Self::Proud => "proud",
            Self::Shy => "shy",
            Self::Unimpressed => "unimpressed",
            Self::Sleepy => "sleepy",
            Self::Focused => "focused",
        }
    }

    pub fn from_str_name(raw: &str) -> Option<Self> {
        let name = raw.trim();
        Self::ALL
            .into_iter()
            .find(|&value| value != Self::Focused && value.as_str().eq_ignore_ascii_case(name))
    }
}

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

fn default_bot_avatar(agent_id: &str) -> ResolvedBotAvatar {
    if agent_id == "main" {
        return ResolvedBotAvatar {
            shape: BotAvatarShape::Circle,
            expression: BotAvatarExpression::Happy,
            color: find_color_by_id("blue").expect("blue palette present"),
        };
    }
    let seed = hash_seed(if agent_id.is_empty() { "bot" } else { agent_id });
    ResolvedBotAvatar {
        shape: BotAvatarShape::ALL[seed as usize % BotAvatarShape::ALL.len()],
        expression: BotAvatarExpression::CALM
            [(seed >> 4) as usize % BotAvatarExpression::CALM.len()],
        color: &BOT_AVATAR_COLORS[(seed >> 8) as usize % BOT_AVATAR_COLORS.len()],
    }
}

pub fn resolve_bot_avatar(agent_id: &str, explicit: Option<&Value>) -> ResolvedBotAvatar {
    let default = default_bot_avatar(agent_id);
    let Some(spec) = explicit else { return default };
    ResolvedBotAvatar {
        shape: spec
            .get("shape")
            .and_then(Value::as_str)
            .and_then(BotAvatarShape::from_str_name)
            .unwrap_or(default.shape),
        expression: spec
            .get("expression")
            .or_else(|| spec.get("mood"))
            .and_then(Value::as_str)
            .and_then(BotAvatarExpression::from_str_name)
            .unwrap_or(default.expression),
        color: spec
            .get("color")
            .and_then(Value::as_str)
            .and_then(find_color_by_id)
            .unwrap_or(default.color),
    }
}

/// One open, round-capped stroke per eye, anchored at (23,31) and (41,31).
/// Path commands are relative so both eyes share the same drawing scale.
fn push_eyes_svg(out: &mut String, expression: BotAvatarExpression, stroke: u32) {
    use BotAvatarExpression::*;
    let (left, right) = match expression {
        Neutral => ("m0 -1 v2", "m0 -1 v2"),
        Attentive => ("m0 -2 v4", "m0 -2 v4"),
        Surprised => ("m-3 3 v-4 a3 3 0 0 1 6 0 v4", "m-3 3 v-4 a3 3 0 0 1 6 0 v4"),
        Excited => ("m-4 2 q1 -9 8 -3", "m-4 -1 q7 -6 8 3"),
        Happy => ("m-4 1 q4 -6 8 0", "m-4 1 q4 -6 8 0"),
        Laughing => ("m-4 2 l4 -5 4 5", "m-4 2 l4 -5 4 5"),
        Angry => ("m-4 -2 l8 4", "m-4 2 l8 -4"),
        Sad => ("m-4 2 q4 -1 7 -5", "m-3 -3 q3 4 7 5"),
        Scared => ("m-3 3 q0 -5 4 -7", "m-1 -4 q4 2 4 7"),
        Suspicious => ("m-4 -1 l8 2", "m-4 0 l8 -3"),
        Confused => ("m-4 1 h7", "m-4 -2 q4 -4 8 -1"),
        Curious => ("m0 -4 v6", "m0 0 v2"),
        Proud => ("m-4 0 q3 -4 8 -2", "m-4 -2 q5 -2 8 2"),
        Shy => ("m-2 1 q2 3 4 1", "m-2 2 q2 2 4 -1"),
        Unimpressed => ("m-4 0 h8", "m-4 0 h8"),
        Sleepy => ("m-4 -1 q4 5 8 0", "m-4 -1 q4 5 8 0"),
        Focused => ("m0 -3.5 v7", "m0 -3.5 v7"),
    };
    let _ = write!(
        out,
        r##"<g stroke="#{stroke:06x}" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" fill="none"><path d="M23 31 {left}"/><path d="M41 31 {right}"/></g>"##
    );
}

const EYE_WIDTH: f32 = 1.15;
const EYE_HEIGHT: f32 = 1.30;

/// A stationary mask per shape. GPUI caches it in the atlas for the current
/// device scale. Only its paint transform changes as the bot moves.
fn body_mask(shape: BotAvatarShape) -> &'static str {
    static MASKS: OnceLock<[String; BotAvatarShape::ALL.len()]> = OnceLock::new();
    &MASKS.get_or_init(|| BotAvatarShape::ALL.map(|shape| {
        let (path, ..) = shape.geometry();
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path d="{path}"/></svg>"#)
    }))[shape as usize]
}

pub(super) fn avatar_silhouette(shape: BotAvatarShape, size: f32, color: Hsla) -> gpui::Svg {
    gpui::svg()
        .data(body_mask(shape).as_bytes())
        .size(px(size))
        .text_color(color)
}

pub(super) fn animated_body(
    face: ResolvedBotAvatar,
    size: f32,
    dark: bool,
    pose: AvatarPose,
    offset: gpui::Point<gpui::Pixels>,
) -> gpui::Svg {
    avatar_silhouette(face.shape, size, hex(face.color.paint(dark).fill))
        .with_transformation(Transformation::rotate(pose.rotation()).with_translation(offset))
}

/// Ease into the safe horizontal extent without stopping abruptly at the edge.
fn bounded_gaze(value: f32, limit: f32) -> f32 {
    const SHOULDER: f32 = 0.45; // face units on either side of the old cutoff
    let distance = value.abs();
    if distance <= limit - SHOULDER {
        return value;
    }
    // The slope tapers from one to zero across the shoulder, with continuous
    // acceleration at both ends. The full stroke still fits inside the body.
    let t = ((limit + SHOULDER - distance) / (2.0 * SHOULDER)).max(0.0);
    (limit - SHOULDER * t.powi(3) * (2.0 - t)).copysign(value)
}

/// One reusable eye mask per expression. Move and blink the mask on the GPU without
/// rasterizing a full avatar for each combination of gaze, eyelid height and head tilt.
pub(super) fn animated_eyes(
    face: ResolvedBotAvatar,
    size: f32,
    dark: bool,
    pose: AvatarPose,
    offset: gpui::Point<gpui::Pixels>,
) -> gpui::Svg {
    static MASKS: OnceLock<[String; BotAvatarExpression::ALL.len()]> = OnceLock::new();
    let masks = MASKS.get_or_init(|| BotAvatarExpression::ALL.map(|expression| {
        let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><g transform="translate(0 1)">"#);
        push_eyes_svg(&mut svg, expression, 0);
        svg.push_str("</g></svg>");
        svg
    }));
    let (_, cx, cy, scale) = face.shape.geometry();
    let angle = pose.rotation();
    let (sin, cos) = angle.0.sin_cos();
    let dy = pose.eye_dy_tenths / 10.0;
    // Leave space for the round stroke ends. The triangle narrows as the eyes look up.
    let max_dx = match face.shape {
        BotAvatarShape::Triangle => 2.0 + 0.55 * dy,
        BotAvatarShape::Capsule => 2.35,
        BotAvatarShape::Cloud => 2.2,
        BotAvatarShape::Droplet => 2.85,
        _ => 3.3,
    };
    let dx = bounded_gaze(pose.eye_dx_tenths / 10.0, max_dx);
    // The narrow vertical working strokes have room for a wider glance on these bodies.
    let dx = match (face.shape, face.expression) {
        (BotAvatarShape::Triangle | BotAvatarShape::Droplet, BotAvatarExpression::Focused) => {
            dx * 1.3
        }
        _ => dx,
    };
    let x = cx - 32.0 + dx;
    let y = cy - 32.0 + dy;
    let unit = size / 64.0;
    let open_height = 1.0 - 0.76 * pose.lid_closure / 100.0;
    gpui::svg()
        .data(masks[face.expression as usize].as_bytes())
        .size(px(size))
        .text_color(hex(face.color.paint(dark).eye))
        .with_transformation(
            Transformation::rotate(angle)
                .with_scaling(gpui::size(
                    scale * EYE_WIDTH,
                    scale * EYE_HEIGHT * open_height,
                ))
                .with_translation(
                    offset
                        + gpui::point(
                            px((x * cos - y * sin) * unit),
                            px((x * sin + y * cos) * unit),
                        ),
                ),
        )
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

/// Live pose in tenths of degrees / face units. Keep fractional values all the
/// way to the GPU, including movement too small to cross a layout pixel.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AvatarPose {
    pub tilt_tenths: f32,
    pub body_dx_tenths: f32,
    pub eye_dx_tenths: f32,
    pub eye_dy_tenths: f32,
    pub lid_closure: f32, // percent closed
}

impl AvatarPose {
    pub(super) fn rotation(self) -> gpui::Radians {
        gpui::Radians((self.tilt_tenths / 10.0).to_radians())
    }
}

/// Builds the full-color SVG document for a bot avatar. With a `cutout` the canvas grows by
/// the band on every side, so the body keeps its size and place.
fn build_bot_avatar_svg(
    resolved: &ResolvedBotAvatar,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
) -> String {
    let (d, cx, cy, scale) = resolved.shape.geometry();
    let mut svg = String::with_capacity(1000);
    let pad = cutout.map_or(0.0, AvatarCutout::width);
    let side = 64.0 + 2.0 * pad;

    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}" viewBox="{o} {o} {side} {side}">"#,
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

    let paint = resolved.color.paint(is_dark);
    let _ = write!(svg, r##"<path d="{d}" fill="#{:06x}"/>"##, paint.fill);
    let _ = write!(
        svg,
        r#"<g transform="translate({cx} {cy}) scale({} {}) translate(-32 -31)">"#,
        scale * EYE_WIDTH,
        scale * EYE_HEIGHT
    );
    push_eyes_svg(&mut svg, resolved.expression, paint.eye);
    svg.push_str("</g>");
    svg.push_str("</svg>");
    svg
}

type AvatarCacheKey = (
    BotAvatarShape,
    BotAvatarExpression,
    &'static str,
    bool,
    Option<AvatarCutout>,
    u16,
);
static AVATAR_CACHE: OnceLock<Mutex<HashMap<AvatarCacheKey, Arc<RenderImage>>>> = OnceLock::new();

/// The layout size including the band around an overlapping stack.
pub fn avatar_canvas_px(face_px: f32, pad: f32) -> f32 {
    (face_px * (64.0 + 2.0 * pad) / 64.0)
        .round()
        .clamp(4.0, 512.0)
}

/// Rasterize a static avatar on the window’s device grid.
fn avatar_image(
    resolved: ResolvedBotAvatar,
    face_px: f32,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
) -> Img {
    let canvas = avatar_canvas_px(face_px, cutout.map_or(0.0, AvatarCutout::width));
    img(move |window: &mut Window, cx: &mut App| {
        let pixels = (canvas * window.scale_factor()).round().max(1.0) as u16;
        Some(rasterize_avatar(
            &resolved,
            is_dark,
            cutout,
            pixels,
            &cx.svg_renderer(),
        ))
    })
    .size(px(canvas))
    .with_fallback(move || fallback_face(resolved.color.paint(is_dark), face_px))
}

fn rasterize_avatar(
    resolved: &ResolvedBotAvatar,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
    canvas_px: u16,
    renderer: &SvgRenderer,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let key = (
        resolved.shape,
        resolved.expression,
        resolved.color.id,
        is_dark,
        cutout,
        canvas_px,
    );
    let cache = AVATAR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return Ok(cached.clone());
    }

    let svg = build_bot_avatar_svg(resolved, is_dark, cutout);
    // The scale-factor API oversamples internally. An exact device-pixel target lets
    // the SVG renderer compute edge coverage directly on the final pixel grid.
    let parsed = renderer.parse_svg(svg.as_bytes())?;
    let side = i32::from(canvas_px).into();
    let rendered = renderer.render_parsed(&parsed, SvgSize::ExactSize(gpui::size(side, side)))?;

    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, rendered.clone());
    }
    Ok(rendered)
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

pub fn bot_accent(agent: Option<&AgentSummary>, id_hint: &str, is_dark: bool) -> BotAccent {
    let paint = resolve_shown_avatar(agent, id_hint).color.paint(is_dark);
    BotAccent {
        fill: hex(paint.fill),
        on_fill: hex(paint.eye),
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
    avatar_image(resolved, size_px, cx.rush_theme().is_dark, Some(cutout))
        .m(px(
            -(avatar_canvas_px(size_px, cutout.width()) - size_px) / 2.0
        ))
        .flex_shrink_0()
        .into_any_element()
}

/// Renders a procedural expressive SVG bot avatar.
pub fn render_bot_avatar(
    agent: Option<&AgentSummary>,
    id_hint: &str,
    size_px: f32,
    cx: &App,
) -> AnyElement {
    render_avatar_preview(resolve_shown_avatar(agent, id_hint), size_px, cx)
}

pub(super) fn render_avatar_preview(
    avatar: ResolvedBotAvatar,
    size_px: f32,
    cx: &App,
) -> AnyElement {
    avatar_image(avatar, size_px, cx.rush_theme().is_dark, None)
        .flex_shrink_0()
        .into_any_element()
}

fn fallback_face(paint: AvatarPaint, size_px: f32) -> AnyElement {
    // Minimal safe fallback if SVG rasterization ever fails.
    let fill = hex(paint.fill);
    let eye_w = (size_px * 0.14).max(2.5);
    let eye_h = (size_px * 0.16).max(3.0);
    let gap = (size_px * 0.16).max(3.0);
    let eye_color = hex(paint.eye);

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
                .child(
                    div()
                        .w(px(eye_w))
                        .h(px(eye_h))
                        .rounded(RADIUS_PILL)
                        .bg(eye_color),
                )
                .child(
                    div()
                        .w(px(eye_w))
                        .h(px(eye_h))
                        .rounded(RADIUS_PILL)
                        .bg(eye_color),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn main_defaults_to_happy_blue_circle() {
        let resolved = resolve_bot_avatar("main", None);
        assert_eq!(resolved.shape, BotAvatarShape::Circle);
        assert_eq!(resolved.expression, BotAvatarExpression::Happy);
        assert_eq!(resolved.color.id, "blue");
    }

    #[test]
    fn main_uses_its_saved_shape_and_color_with_its_usual_resting_eyes() {
        let spec = json!({ "shape": "triangle", "color": "red" });
        let resolved = resolve_bot_avatar("main", Some(&spec));
        assert_eq!(resolved.shape, BotAvatarShape::Triangle);
        assert_eq!(resolved.expression, BotAvatarExpression::Happy);
        assert_eq!(resolved.color.id, "red");
    }

    #[test]
    fn main_uses_lavender_blue_in_both_appearances() {
        assert_eq!(bot_accent(None, "main", false).fill, hex(0x5E6AD2));
        assert_eq!(bot_accent(None, "main", true).fill, hex(0x5F6BD3));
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
    fn each_eye_mask_has_one_open_stroke_per_eye() {
        for expression in BotAvatarExpression::ALL {
            let mut eyes = String::new();
            push_eyes_svg(&mut eyes, expression, 0x000000);
            assert_eq!(eyes.matches("<path ").count(), 2);
            assert_eq!(eyes.matches("<").count(), 4); // group, two eyes, end group
            assert_eq!(eyes.matches('m').count(), 2); // one relative starting offset per eye
        }
    }

    #[test]
    fn sidebar_triangle_raster_matches_the_window_pixel_grid() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let resolved = resolve_bot_avatar("peer", Some(&json!({"shape": "triangle"})));
        for scale in [1.0, 1.5, 2.0] {
            let side = (56.0 * scale) as u16;
            let image = rasterize_avatar(&resolved, false, None, side, &renderer).unwrap();
            assert_eq!(i32::from(image.size(0).width), i32::from(side));
            let alpha = image
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3]);
            assert!(alpha.filter(|a| (26..230).contains(a)).count() > usize::from(side) / 2);
        }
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
                let image = rasterize_avatar(&resolved, true, None, 64, &renderer)
                    .unwrap_or_else(|_| panic!("failed for {shape:?} / {expression:?}"));
                let size = image.size(0);
                assert!(
                    i32::from(size.width) > 0 && i32::from(size.height) > 0,
                    "zero-sized avatar {shape:?} / {expression:?}"
                );
            }
        }
    }

    fn stacked_cutout(size_px: f32) -> AvatarCutout {
        AvatarCutout::new(
            size_px * STACK_GAP_SHARE,
            size_px,
            crate::theme::hex(0x1a2b3c),
        )
    }

    #[test]
    fn a_stacked_avatar_cuts_a_gap_shaped_like_itself() {
        let resolved = resolve_bot_avatar("reviewer", None);
        let (body, ..) = resolved.shape.geometry();
        // 16px avatar, 2px gap: 8 units of the 64-unit face on every side.
        let svg = build_bot_avatar_svg(&resolved, true, Some(stacked_cutout(16.0)));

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
    fn animated_masks_use_the_original_silhouette_and_have_no_baked_pose() {
        for shape in BotAvatarShape::ALL {
            let mask = body_mask(shape);
            assert!(mask.contains(shape.geometry().0));
            assert_eq!(mask.matches("<path ").count(), 1);
            assert!(!mask.contains("transform="));
        }
    }

    #[test]
    fn a_plain_avatar_keeps_its_bare_face() {
        let resolved = resolve_bot_avatar("reviewer", None);
        let svg = build_bot_avatar_svg(&resolved, true, None);
        assert!(svg.contains(r#"viewBox="0 0 64 64""#), "{svg}");
        assert!(!svg.contains("#1a2b3c"));
    }

    #[test]
    fn the_cutout_grows_the_image_by_the_band_on_each_side() {
        assert_eq!(avatar_canvas_px(64.0, stacked_cutout(16.0).width()), 80.0);
    }
}
