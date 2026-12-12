use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{
    AnyElement, App, Global, Hsla, ImageCacheError, Img, IntoElement as _, RenderImage,
    Styled as _, Window, img, px,
};

use rushdino_dino::{ExpressionMix, Marking, Pose};
use serde_json::Value;

use crate::models::AgentSummary;
use crate::theme::{ActiveRushTheme as _, BOT_AVATAR_COLORS, BotAvatarColorSpec, hex};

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

/// Live pose in tenths of degrees / face units before frame caching.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AvatarPose {
    pub tilt_tenths: f32,
    pub body_dx_tenths: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub breath: f32,
    pub eye_dx_tenths: f32,
    pub eye_dy_tenths: f32,
    pub lid_closure: f32, // percent closed
    pub wink: f32,        // extra closure of the near eye, 0..1
}

impl AvatarPose {
    pub(super) fn rotation(self) -> gpui::Radians {
        gpui::Radians((self.tilt_tenths / 10.0).to_radians())
    }
}

type AvatarCacheKey = (
    BotAvatarShape,
    ExpressionMix,
    u32,
    Pose,
    Option<AvatarCutout>,
    u16,
);

// Image data and GPUI's atlas entries share this bounded, per-App lifetime.
#[derive(Default)]
struct AvatarCache {
    images: HashMap<AvatarCacheKey, Arc<RenderImage>>,
    order: VecDeque<AvatarCacheKey>,
    bytes: usize,
}
impl Global for AvatarCache {}
const AVATAR_CACHE_BYTES: usize = 24 * 1024 * 1024;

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
    live: Option<(Pose, ExpressionMix)>,
) -> Img {
    let (pose, expression) = live.unwrap_or_else(|| (Pose::default(), resolved.expression.into()));
    let pose = pose.with_marking(resolved.marking);
    let canvas = avatar_canvas_px(face_px, cutout.map_or(0.0, AvatarCutout::width));
    img(move |window: &mut Window, cx: &mut App| {
        let pixels = (canvas * window.scale_factor()).round().clamp(1.0, 1024.0) as u16;
        let key = (
            resolved.shape,
            expression,
            resolved.color.skin(is_dark),
            pose,
            cutout,
            pixels,
        );
        if let Some(image) = cx.default_global::<AvatarCache>().images.get(&key) {
            return Some(Ok::<_, ImageCacheError>(image.clone()));
        }
        let outline = cutout.map(|cutout| {
            let width =
                (cutout.width() * f32::from(pixels) / (64.0 + 2.0 * cutout.width())).round() as u16;
            (width, cutout.surface_rgb)
        });
        let data = rushdino_dino::render(key.0, key.1, key.2, key.3, pixels, outline);
        let buffer = image::RgbaImage::from_raw(u32::from(pixels), u32::from(pixels), data)
            .expect("dinosaur renderer returns one BGRA pixel per canvas pixel");
        let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        let bytes = usize::from(pixels) * usize::from(pixels) * 4;
        let mut evicted = Vec::new();
        {
            let cache = cx.default_global::<AvatarCache>();
            while cache.bytes + bytes > AVATAR_CACHE_BYTES {
                let Some(old) = cache.order.pop_front() else {
                    break;
                };
                if let Some(image) = cache.images.remove(&old) {
                    cache.bytes -= usize::from(old.5) * usize::from(old.5) * 4;
                    evicted.push(image);
                }
            }
            cache.bytes += bytes;
            cache.order.push_back(key);
            cache.images.insert(key, image.clone());
        }
        if !evicted.is_empty() {
            // Earlier sprites in this frame may still reference these atlas
            // tiles. Retire them only after GPUI has submitted the frame.
            window.on_next_frame(move |window, cx| {
                for old in evicted {
                    cx.drop_image(old, Some(window));
                }
            });
        }
        Some(Ok(image))
    })
    .size(px(canvas))
}

pub(super) fn animated_avatar(
    face: ResolvedBotAvatar,
    size: f32,
    dark: bool,
    (pose, y): (AvatarPose, f32),
    expression: ExpressionMix,
    props: rushdino_dino::Props,
    scale: f32,
) -> Img {
    let (rig, [x, y]) = project(pose, y, size, scale);
    let rig = rig.with_props(props);
    avatar_image(face, size, dark, None, Some((rig, expression)))
        .absolute()
        .left(px(x))
        .top(px(y))
}

fn project(pose: AvatarPose, y: f32, size: f32, scale: f32) -> (Pose, [f32; 2]) {
    // GPUI snaps image bounds to device pixels. Split off only whole pixels
    // for layout so slow weight shifts stay continuous across snap points.
    let offset = [pose.body_dx_tenths * size / 640., y].map(|v| v * scale);
    let [x, y] = offset.map(|v| v.round() / scale);
    let rig = Pose::new(
        [pose.pitch, pose.yaw, pose.tilt_tenths / 10.],
        [pose.eye_dx_tenths / 10., pose.eye_dy_tenths / 10.],
        pose.lid_closure,
    )
    .with_motion(offset.map(|v| v - v.round()), pose.breath)
    .with_wink(pose.wink);
    (rig, [x, y])
}

pub fn resolve_shown_avatar(agent: Option<&AgentSummary>, id_hint: &str) -> ResolvedBotAvatar {
    let id = agent.map(|a| a.id.as_str()).unwrap_or(id_hint);
    resolve_bot_avatar(id, agent.and_then(|a| a.avatar.as_ref()))
}

/// A bot's color carried outside its avatar (send button, name pill), so the operator sees
/// at a glance who they are talking to. `on_fill` keeps text legible on that fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotAccent {
    pub fill: Hsla,
    pub on_fill: Hsla,
}

pub fn bot_accent(agent: Option<&AgentSummary>, id_hint: &str, is_dark: bool) -> BotAccent {
    let paint = resolve_shown_avatar(agent, id_hint).color.paint(is_dark);
    BotAccent {
        fill: hex(paint.fill),
        on_fill: hex(paint.on_fill),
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
    avatar_image(
        resolved,
        size_px,
        cx.rush_theme().is_dark,
        Some(cutout),
        None,
    )
    .m(px(
        -(avatar_canvas_px(size_px, cutout.width()) - size_px) / 2.0
    ))
    .flex_shrink_0()
    .into_any_element()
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
    avatar_image(avatar, size_px, cx.rush_theme().is_dark, None, None)
        .flex_shrink_0()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn main_defaults_to_happy_blue_rex() {
        let resolved = resolve_bot_avatar("main", None);
        assert_eq!(resolved.shape, BotAvatarShape::Rex);
        assert_eq!(resolved.expression, BotAvatarExpression::Happy);
        assert_eq!(resolved.color.id, "blue");
    }

    #[test]
    fn main_uses_its_saved_shape_and_color_with_its_usual_resting_eyes() {
        let spec = json!({ "shape": "triangle", "color": "red" });
        let resolved = resolve_bot_avatar("main", Some(&spec));
        assert_eq!(resolved.shape, BotAvatarShape::Triceratops);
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
    fn legacy_defaults_are_stable_and_saved_choices_keep_the_bots_markings() {
        let architect = resolve_bot_avatar("architect", None);
        assert_eq!(architect.shape, BotAvatarShape::Triceratops);
        assert_eq!(architect.color.id, "pink");
        let spec = serde_json::json!({"shape":"spinosaurus", "color":"coral"});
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

    fn stacked_cutout(size_px: f32) -> AvatarCutout {
        AvatarCutout::new(
            size_px * STACK_GAP_SHARE,
            size_px,
            crate::theme::hex(0x1a2b3c),
        )
    }

    #[test]
    fn stored_shape_ids_keep_their_species_order() {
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
        for (shape, id) in BotAvatarShape::ALL.into_iter().zip(ids) {
            assert_eq!(shape.as_str(), id);
            assert_eq!(BotAvatarShape::from_str_name(id), Some(shape));
        }
    }

    #[test]
    fn changing_the_skin_preserves_species_and_expression_for_every_picker_combination() {
        let mut portraits = std::collections::HashSet::new();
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
                let preview = rushdino_dino::render(
                    face.shape,
                    face.expression,
                    face.color.skin(false),
                    Pose::default(),
                    32,
                    None,
                );
                assert!(portraits.insert(preview), "{species:?} / {}", color.id);
            }
        }
    }

    #[test]
    fn the_cutout_grows_the_image_by_the_band_on_each_side() {
        assert_eq!(avatar_canvas_px(64.0, stacked_cutout(16.0).width()), 80.0);
    }

    #[test]
    fn portraits_keep_their_silhouette_on_a_blink_and_fit_during_a_turn() {
        use rushdino_dino::{Pose, render};
        let skin = resolve_bot_avatar("main", None).color.skin(false);
        let alpha = |frame: &[u8]| {
            frame
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect::<Vec<_>>()
        };
        let mut silhouettes = std::collections::HashSet::new();
        for species in BotAvatarShape::ALL {
            let draw = |pose| render(species, BotAvatarExpression::Happy, skin, pose, 84, None);
            let rest = draw(Pose::default());
            let blink = draw(Pose::new([0.; 3], [0.; 2], 100.));
            let mask = alpha(&rest);
            assert!(
                silhouettes.insert(mask.clone()),
                "{species:?} needs a unique outline"
            );
            assert_ne!(rest, blink);
            // Both eyes close while the crown stays in place. The jaw may shift.
            assert_eq!(mask[..84 * 36], alpha(&blink)[..84 * 36]);
            for (x, y, roll) in [(-3.3, -1.5, 45.), (3.3, 1.5, -45.), (3.3, -1.5, 135.)] {
                let turned = alpha(&draw(Pose::new([y * 3.5, x * 3.4, roll], [x, y], 0.)));
                assert_ne!(turned, mask);
                for (i, a) in turned.iter().enumerate() {
                    if matches!(i % 84, 0 | 83) || matches!(i / 84, 0 | 83) {
                        assert_eq!(*a, 0, "{species:?} clipped at {roll} degrees");
                    }
                }
            }
        }
    }

    #[test]
    fn species_keep_different_eyes_and_smiles_in_the_same_colour_and_pose() {
        use BotAvatarShape::{
            Ankylosaurus, Brachiosaurus, Carnotaurus, Parasaurolophus, Raptor, Rex,
        };
        let features = |shape| {
            let draw = |blink| {
                rushdino_dino::render(
                    shape,
                    BotAvatarExpression::Happy,
                    0x6584ff,
                    Pose::new([0., -16., 0.], [0.; 2], blink),
                    112,
                    None,
                )
            };
            // A blink isolates the moving lids and brows from the static crest.
            let open = draw(0.);
            let shut = draw(100.);
            let pixels = open.as_chunks::<4>().0;
            let eyes = pixels
                .iter()
                .zip(shut.as_chunks::<4>().0)
                .filter(|(a, b)| a != b)
                .count();
            // Measure the dark mouth below the nose, excluding warm bills and
            // cream chins. The long-neck's mouth sits higher than the others.
            let smile = pixels.as_chunks::<112>().0[61..]
                .iter()
                .map(|row| {
                    row.iter()
                        .filter(|&&[b, g, r, a]| a == 255 && g < 95 && b < 125 && r > b)
                        .count()
                })
                .max()
                .unwrap();
            (eyes, smile)
        };
        let (rex_eyes, _) = features(Rex);
        let (button_eyes, _) = features(Ankylosaurus);
        let (almond_eyes, grin) = features(Raptor);
        let (_, wide) = features(Carnotaurus);
        let (_, small) = features(Brachiosaurus);
        let (_, bill) = features(Parasaurolophus);
        assert!(button_eyes * 5 < almond_eyes * 4 && almond_eyes * 5 < rex_eyes * 4);
        assert!(small * 5 < grin * 4 && grin * 5 < bill * 4 && bill < wide);
    }

    #[test]
    fn all_saved_expressions_and_the_working_face_render_at_chip_size() {
        use rushdino_dino::{Pose, render};
        for species in BotAvatarShape::ALL {
            for expression in BotAvatarExpression::ALL {
                let image = render(species, expression, 0x747bf7, Pose::default(), 16, None);
                assert_eq!(image.len(), 16 * 16 * 4);
                let opaque = image
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] == 255)
                    .count();
                assert!(
                    (45..200).contains(&opaque),
                    "{species:?} / {expression:?} covers {opaque} pixels"
                );
            }
        }
        assert!(BotAvatarExpression::from_str_name("focused").is_none());
    }

    #[test]
    fn a_closed_smile_stays_attached_to_the_head_when_gaze_changes() {
        for shape in BotAvatarShape::ALL {
            let render = |x, y| {
                let pose = Pose::new([0.; 3], [x, y], 0.);
                rushdino_dino::render(
                    shape,
                    BotAvatarExpression::Laughing,
                    0x747bf7,
                    pose,
                    84,
                    None,
                )
            };
            assert!(
                render(-3., -1.) == render(3., 1.),
                "{shape:?} slid its closed lids"
            );
        }
    }

    // At inspector size, count warm ivory pixels on either side of the
    // smile. The tongue and even the warmest chin are darker than enamel.
    fn visible_teeth(shape: BotAvatarShape, face: ExpressionMix, yaw: f32) -> [usize; 2] {
        let image = rushdino_dino::render(
            shape,
            face,
            resolve_bot_avatar("main", None).color.skin(false),
            Pose::new([0., yaw, 0.], [0.; 2], 0.),
            112,
            None,
        );
        let pixels = image.as_chunks::<4>().0;
        [34..52, 52..70].map(|xs| {
            (76..95)
                .flat_map(|y| &pixels[y * 112 + xs.start..y * 112 + xs.end])
                .filter(|&&[b, g, r, a]| a == 255 && r > 230 && g > 204 && b.saturating_add(6) < r)
                .count()
        })
    }

    #[test]
    fn both_teeth_show_head_on_and_only_the_far_one_recedes_on_a_turn() {
        use BotAvatarExpression::{Excited, Happy, Laughing, Neutral};
        use BotAvatarShape::{Carnotaurus, Raptor, Rex};
        for shape in [Rex, Carnotaurus, Raptor] {
            for smile in [Happy, Excited, Laughing] {
                let teeth = |yaw| visible_teeth(shape, smile.into(), yaw);
                let [far, near] = teeth(-16.);
                let [rest, _] = teeth(0.);
                let [turned, visible] = teeth(10.);
                assert!(far > rest && rest > turned, "{shape:?} {smile:?}");
                assert!(near > 0 && visible > near / 2, "{shape:?} {smile:?}");
            }
            assert_eq!(visible_teeth(shape, Neutral.into(), -16.), [0, 0]);
        }
    }

    #[test]
    fn toothless_expressions_do_not_flash_a_fang_during_a_blend() {
        use BotAvatarExpression::{Focused, Happy, Laughing, Sad, Surprised};
        let teeth = |from: BotAvatarExpression, to: BotAvatarExpression, step: u8| {
            let mut weights = [0.; BotAvatarExpression::ALL.len()];
            weights[from as usize] = f32::from(10 - step);
            weights[to as usize] = f32::from(step);
            visible_teeth(BotAvatarShape::Rex, ExpressionMix::new(weights), 0.)
        };
        for step in 0..=10 {
            assert_eq!(teeth(Focused, Surprised, step), [0, 0]);
            assert_eq!(teeth(Surprised, Sad, step), [0, 0]);
            assert!(teeth(Happy, Laughing, step).iter().all(|&n| n > 0));
        }
    }

    #[test]
    fn blended_expressions_are_independent_of_total_weight() {
        let portrait = |working, done| {
            let mut weights = [0.; BotAvatarExpression::ALL.len()];
            weights[BotAvatarExpression::Focused as usize] = working;
            weights[BotAvatarExpression::Laughing as usize] = done;
            rushdino_dino::render(
                BotAvatarShape::Rex,
                ExpressionMix::new(weights),
                0x747bf7,
                Pose::default(),
                84,
                None,
            )
        };
        let mid = portrait(0.5, 0.5);
        assert!(mid == portrait(0.125, 0.125));
        assert!(mid != portrait(1., 0.) && mid != portrait(0., 1.));
    }

    #[test]
    fn slow_weight_shifts_cross_physical_pixel_boundaries_without_a_jump() {
        for scale in [1., 1.5, 2.] {
            let side = (56. * scale) as u16;
            let center = |y: f32| {
                let (rig, [_, top]) = project(AvatarPose::default(), y, 56., scale);
                let frame = rushdino_dino::render(
                    BotAvatarShape::Rex,
                    BotAvatarExpression::Happy,
                    0x747bf7,
                    rig,
                    side,
                    None,
                );
                let mut moment = 0u64;
                let mut mass = 0u64;
                for (row, pixels) in frame.chunks_exact(usize::from(side) * 4).enumerate() {
                    let alpha: u64 = pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| u64::from(p[3]))
                        .sum();
                    moment += row as u64 * alpha;
                    mass += alpha;
                }
                top * scale + moment as f32 / mass as f32
            };
            let origin = center(0.);
            for i in -24..=24 {
                let y = i as f32 / 24.;
                let drift = (center(y) - origin - y * scale).abs();
                assert!(drift < 0.04, "at {scale}x moving {y}pt drifted {drift}px");
            }
        }
    }

    #[test]
    fn a_wink_only_changes_the_near_eye() {
        let draw = |wink| {
            rushdino_dino::render(
                BotAvatarShape::Raptor,
                BotAvatarExpression::Happy,
                0x747bf7,
                Pose::new([-4., -15., 0.], [0., 0.], 0.).with_wink(wink),
                128,
                None,
            )
        };
        let (open, wink) = (draw(0.), draw(1.));
        assert_ne!(open, wink);
        for (a, b) in open
            .as_chunks::<512>()
            .0
            .iter()
            .zip(wink.as_chunks::<512>().0)
        {
            assert_eq!(&a[..256], &b[..256]);
        }
    }

    #[test]
    fn thinking_keeps_the_face_visible_below_a_moving_bubble() {
        for species in BotAvatarShape::ALL {
            let draw = |phase| {
                rushdino_dino::render(
                    species,
                    BotAvatarExpression::Confused,
                    0x747bf7,
                    Pose::default().with_thought(1., phase),
                    56,
                    None,
                )
            };
            let start = draw(0.);
            let floated = draw(0.25);
            let split = 20 * 56 * 4;
            assert!(
                start[..split] != floated[..split],
                "{species:?} bubble stayed still"
            );
            assert!(
                start[split..] == floated[split..],
                "bubble motion moved {species:?}'s face"
            );
            let solid = start[split..]
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] == 255)
                .count();
            assert!(solid > 450, "{species:?} lost its portrait when thinking");
        }
    }

    #[test]
    fn stacked_band_follows_the_head_without_resizing_or_recoloring_it() {
        use rushdino_dino::{Pose, render};
        for species in BotAvatarShape::ALL {
            let face = |side, band| {
                render(
                    species,
                    BotAvatarExpression::Happy,
                    0x747bf7,
                    Pose::default(),
                    side,
                    band,
                )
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
