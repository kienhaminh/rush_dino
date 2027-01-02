use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use futures::FutureExt as _;
use gpui::{
    AnyElement, App, Global, ImageCacheError, Img, IntoElement as _, RenderImage, Styled as _,
    Window, img, px,
};

use rushdino_dino::{
    Marking,
    portrait::{Appearance, Frame, State},
};
use serde_json::Value;

use crate::models::AgentSummary;
use crate::theme::{ActiveRushTheme as _, BOT_AVATAR_COLORS, BotAvatarColorSpec};

pub use rushdino_dino::{Expression as BotAvatarExpression, Species as BotAvatarShape};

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
    marking: Marking,
}

impl ResolvedBotAvatar {
    // Slots in BOT_AVATAR_COLORS that show the original SVG without tinting.
    fn original(shape: BotAvatarShape) -> &'static BotAvatarColorSpec {
        const IDS: [&str; 16] = [
            "blue",
            "amber",
            "coral",
            "turquoise",
            "green",
            "red",
            "pink",
            "purple",
            "sky",
            "orange",
            "brown",
            "plum",
            "cream",
            "grey",
            "lime",
            "ink",
        ];
        find_color_by_id(IDS[shape as usize]).expect("portrait palette entry")
    }

    pub(super) fn with_shape(mut self, shape: BotAvatarShape) -> Self {
        if self.color == Self::original(self.shape) {
            self.color = Self::original(shape);
        }
        self.shape = shape;
        self
    }

    fn appearance(self, dark: bool) -> Appearance {
        Appearance {
            species: self.shape,
            expression: self.expression,
            marking: self.marking,
            skin: (self.color != Self::original(self.shape)).then(|| self.color.skin(dark)),
        }
    }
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
            marking: Marking::Natural,
            shape: BotAvatarShape::Rex,
            expression: BotAvatarExpression::Happy,
            color: find_color_by_id("blue").expect("blue palette present"),
        };
    }
    let seed = hash_seed(if agent_id.is_empty() { "bot" } else { agent_id });
    ResolvedBotAvatar {
        // Keep the original modulus for legacy IDs and Reset. Newly created
        // bots receive an explicit pair from the server's expanded pool.
        shape: BotAvatarShape::ALL[seed as usize % 8],
        // Mix both halves so sequential IDs do not cluster on one pattern.
        marking: match ((seed >> 13) ^ (seed >> 24)) & 3 {
            1 => Marking::Spots,
            2 => Marking::Stripes,
            3 => Marking::Petals,
            _ => Marking::Natural,
        },
        expression: BotAvatarExpression::CALM
            [(seed >> 4) as usize % BotAvatarExpression::CALM.len()],
        color: &BOT_AVATAR_COLORS[(seed >> 8) as usize % 12],
    }
}

pub fn resolve_bot_avatar(agent_id: &str, explicit: Option<&Value>) -> ResolvedBotAvatar {
    let default = default_bot_avatar(agent_id);
    let Some(spec) = explicit else { return default };
    ResolvedBotAvatar {
        marking: default.marking,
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
    fn width(self) -> f32 {
        self.width_centi as f32 / 100.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct AvatarCacheKey {
    face: Appearance,
    cutout: Option<AvatarCutout>,
    pixels: u16,
}

impl AvatarCacheKey {
    fn bytes(self) -> usize {
        usize::from(self.pixels).pow(2) * 4
    }

    fn render(self, frame: &Frame) -> Arc<RenderImage> {
        let outline = self.cutout.map(|cutout| {
            let width = (cutout.width() * f32::from(self.pixels) / (64.0 + 2.0 * cutout.width()))
                .round() as u16;
            (width, cutout.surface_rgb)
        });
        let data = self.face.render(frame, self.pixels, outline);
        let side = u32::from(self.pixels);
        let buffer =
            image::RgbaImage::from_raw(side, side, data).expect("one BGRA pixel per canvas pixel");
        Arc::new(RenderImage::new([image::Frame::new(buffer)]))
    }
}

// Only non-animated portraits share the roster cache.
#[derive(Default)]
struct AvatarCache {
    images: HashMap<AvatarCacheKey, Arc<RenderImage>>,
    order: VecDeque<AvatarCacheKey>,
    bytes: usize,
}
impl Global for AvatarCache {}
const AVATAR_CACHE_BYTES: usize = 20 * 1024 * 1024;

impl AvatarCache {
    fn image(&mut self, key: AvatarCacheKey) -> (Arc<RenderImage>, Vec<Arc<RenderImage>>) {
        let mut evicted = Vec::new();
        if let Some(image) = self.images.get(&key) {
            return (image.clone(), evicted);
        }
        let image = key.render(&Frame::still(State::Rest));
        while self.bytes + key.bytes() > AVATAR_CACHE_BYTES {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(image) = self.images.remove(&old) {
                self.bytes -= old.bytes();
                evicted.push(image);
            }
        }
        self.bytes += key.bytes();
        self.order.push_back(key);
        self.images.insert(key, image.clone());
        (image, evicted)
    }
}

/// The layout size including the band around an overlapping stack.
pub fn avatar_canvas_px(face_px: f32, pad: f32) -> f32 {
    (face_px * (64.0 + 2.0 * pad) / 64.0)
        .round()
        .clamp(4.0, 512.0)
}

fn avatar_image(
    resolved: ResolvedBotAvatar,
    face_px: f32,
    is_dark: bool,
    cutout: Option<AvatarCutout>,
) -> Img {
    let canvas = avatar_canvas_px(face_px, cutout.map_or(0.0, AvatarCutout::width));
    let face = resolved.appearance(is_dark);
    img(move |window: &mut Window, cx: &mut App| {
        let pixels = (canvas * window.scale_factor()).round().clamp(1.0, 1024.0) as u16;
        let key = AvatarCacheKey {
            face,
            cutout,
            pixels,
        };
        let (image, evicted) = cx.default_global::<AvatarCache>().image(key);
        if !evicted.is_empty() {
            // Earlier sprites in this frame may still reference these atlas
            // tiles. Retire them only after GPUI has submitted the frame.
            window.on_next_frame(move |window, cx| {
                for old in evicted {
                    cx.drop_image(old, Some(window));
                }
            });
        }
        Some(Ok::<_, ImageCacheError>(image))
    })
    .size(px(canvas))
}

type Sample = (Frame, Arc<RenderImage>);

/// Per mounted inspector. Present the last complete frame while a worker
/// rasterizes the next one. A slow worker never accumulates a queue.
pub(super) struct LiveAvatar {
    key: AvatarCacheKey,
    shown: Sample,
    pending: Option<gpui::Task<Sample>>,
}

impl LiveAvatar {
    pub(super) fn release(self, window: &mut Window, cx: &mut App) {
        cx.drop_image(self.shown.1, Some(window));
    }

    fn present(&mut self, next: Sample, window: &mut Window) {
        let (_, old) = std::mem::replace(&mut self.shown, next);
        window.on_next_frame(move |window, cx| cx.drop_image(old, Some(window)));
    }

    pub(super) fn show(
        slot: &mut Option<Self>,
        face: ResolvedBotAvatar,
        size: f32,
        frame: Frame,
        window: &mut Window,
        cx: &mut App,
    ) -> (Img, Frame) {
        let key = AvatarCacheKey {
            face: face.appearance(cx.rush_theme().is_dark),
            pixels: (size * window.scale_factor()).round().clamp(1., 1024.) as u16,
            cutout: None,
        };
        // The first frame is synchronous so mounting or switching a bot
        // never shows a placeholder or the previous bot's face.
        let live = slot.get_or_insert_with(|| Self {
            key,
            shown: (frame, key.render(&frame)),
            pending: None,
        });
        if live.key != key || frame.is_still() {
            live.pending = None;
            if live.key != key || live.shown.0 != frame {
                live.key = key;
                live.present((frame, key.render(&frame)), window);
            }
        } else {
            if let Some(result) = live.pending.as_mut().and_then(|task| task.now_or_never()) {
                live.pending = None;
                live.present(result, window);
            }
            if live.pending.is_none() && live.shown.0 != frame {
                live.pending = Some(
                    cx.background_executor()
                        .spawn(async move { (frame, key.render(&frame)) }),
                );
            }
        }
        (img(live.shown.1.clone()).size(px(size)), live.shown.0)
    }
}

pub fn resolve_shown_avatar(agent: Option<&AgentSummary>, id_hint: &str) -> ResolvedBotAvatar {
    let id = agent.map(|a| a.id.as_str()).unwrap_or(id_hint);
    resolve_bot_avatar(id, agent.and_then(|a| a.avatar.as_ref()))
}

/// Renders a dinosaur portrait for a bot.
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resolve_bot_avatar_defaults_hashes_and_preserves_markings() {
        let spec = json!({ "shape": "triangle", "color": "red" });
        let resolved = resolve_bot_avatar("main", Some(&spec));
        assert_eq!(resolved.shape, BotAvatarShape::Triceratops);
        assert_eq!(resolved.expression, BotAvatarExpression::Happy);
        assert_eq!(resolved.color.id, "red");

        // Pinned in crates/agent `template.rs` too: new bots get their stored avatar from it.
        assert_eq!(hash_seed("architect"), 172_442_964);

        let architect = resolve_bot_avatar("architect", None);
        assert_eq!(architect.shape, BotAvatarShape::Triceratops);
        assert_eq!(architect.color.id, "pink");
        let spec = json!({"shape":"spinosaurus", "color":"coral"});
        let mut marks = std::collections::HashSet::new();
        for n in 0..100 {
            let id = format!("peer-{n}");
            let chosen = resolve_bot_avatar(&id, Some(&spec));
            assert_eq!(chosen.shape, BotAvatarShape::Spinosaurus);
            assert_eq!(chosen.color.id, "coral");
            assert_eq!(chosen.marking, resolve_bot_avatar(&id, None).marking);
            marks.insert(chosen.marking);
        }
        assert_eq!(marks.len(), 4);
    }

    #[test]
    fn stored_shape_ids_and_palette_switches_follow_species() {
        let ids = [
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
        assert_eq!(ids.len(), BotAvatarShape::ALL.len());
        let rex = resolve_bot_avatar("main", None);
        for (shape, id) in BotAvatarShape::ALL.into_iter().zip(ids) {
            assert_eq!(shape.as_str(), id);
            assert_eq!(BotAvatarShape::from_str_name(id), Some(shape));
            let original = rex.with_shape(shape);
            for dark in [false, true] {
                assert_eq!(original.appearance(dark), Appearance::new(shape));
            }
        }
        let custom = resolve_bot_avatar("main", Some(&json!({"color":"red"})));
        let stego = custom.with_shape(BotAvatarShape::Stegosaurus);
        assert_eq!(stego.appearance(false).skin, Some(custom.color.skin(false)));
    }

    #[test]
    fn changing_the_skin_preserves_species_and_expression_for_every_picker_combination() {
        for species in BotAvatarShape::ALL {
            for color in &BOT_AVATAR_COLORS {
                let saved = json!({
                    "shape": species.as_str(),
                    "color": color.id,
                    "expression": "curious",
                });
                let face = resolve_bot_avatar("main", Some(&saved));
                assert_eq!(face.shape, species);
                assert_eq!(face.expression, BotAvatarExpression::Curious);
                assert_eq!(face.color.id, color.id);
            }
        }
        // Verify rendered skin+species pixels stay distinct across a representative 2x3 sample.
        let mut portraits = std::collections::HashSet::new();
        for species in [BotAvatarShape::Rex, BotAvatarShape::Triceratops] {
            for color in &BOT_AVATAR_COLORS[..3] {
                let saved = json!({
                    "shape": species.as_str(),
                    "color": color.id,
                    "expression": "curious",
                });
                let preview = resolve_bot_avatar("main", Some(&saved))
                    .appearance(false)
                    .render(&Frame::still(State::Rest), 32, None);
                assert!(portraits.insert(preview), "{species:?} / {}", color.id);
            }
        }
    }

    #[test]
    fn avatar_cache_retains_roster_images_during_live_playback() {
        use rushdino_dino::portrait::Motion;
        let mut cache = AvatarCache::default();
        let key = |i: usize| AvatarCacheKey {
            face: Appearance {
                skin: Some(BOT_AVATAR_COLORS[i % BOT_AVATAR_COLORS.len()].skin(false)),
                ..Appearance::new(BotAvatarShape::ALL[i % BotAvatarShape::ALL.len()])
            },
            pixels: 68,
            cutout: None,
        };
        let roster: Vec<_> = (0..4).map(|i| cache.image(key(i)).0).collect();
        let mut motion = Motion::default();
        let live = AvatarCacheKey {
            pixels: 288,
            ..key(0)
        };
        for _ in 0..2 {
            let frame = motion.advance(State::Reading, 1. / 60., false);
            std::hint::black_box(live.render(&frame));
        }
        for (i, old) in roster.iter().enumerate() {
            assert!(Arc::ptr_eq(old, &cache.image(key(i)).0));
        }
        assert_eq!(cache.bytes, 4 * 68 * 68 * 4);
    }

    #[test]
    fn stacked_band_follows_the_head_without_resizing_or_recoloring_it() {
        for species in BotAvatarShape::ALL {
            let face = |side, band| {
                Appearance::new(species).render(&Frame::still(State::Rest), side, band)
            };
            let bare = face(16, None);
            let stack = face(20, Some((2, 0x1a2b3c)));
            let pixels = stack.as_chunks::<4>().0;
            assert_eq!(pixels[0][3], 0);
            assert!(pixels.contains(&[0x3c, 0x2b, 0x1a, 255]));
            for (i, pixel) in bare.as_chunks::<4>().0.iter().enumerate() {
                if pixel[3] == 255 {
                    assert_eq!(pixels[(i / 16 + 2) * 20 + (i % 16 + 2)], *pixel);
                }
            }
        }
    }
}
