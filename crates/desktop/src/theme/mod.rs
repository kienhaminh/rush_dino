use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, BoxShadow, Div, ElementId, Entity, Global, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Window,
    WindowAppearance, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_base::{Easing, Spring};
use gpui_component::{
    Colorize as _, Icon, IconName, MotionTokens, Sizable, Size, Theme as ComponentTheme,
    ThemeColor, ThemeMode,
    dialog::DialogEntrance,
    h_flex,
    input::{AnyInputState, Input, InputState, Textarea, TextareaState},
    select::{Select, SelectDelegate, SelectItem},
    v_flex,
};
use serde::{Deserialize, Serialize};

use crate::fonts::{MONO_FONT_FAMILY, UI_FONT_FAMILY};

mod dialogs;
mod motion;
mod states;
pub use dialogs::*;
pub use motion::*;
pub use states::*;

/// User-selectable appearance preference (`docs/design.md` §5.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearancePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearancePreference {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// Corner radii: four for components (`DESIGN_RULES.md`), then two that are not component
/// corners. A container that wraps a rounded child with a gap uses the child's corner plus the
/// gap (the segmented track), so nested corners stay concentric.
/// Small controls: `sm` buttons and fields, tags, chips, swatches, check marks.
pub const RADIUS_SM: Pixels = px(6.0);
/// `md` controls (32px buttons, fields, selects): the same quarter-height shape as `sm`.
pub const RADIUS_CONTROL: Pixels = px(8.0);
/// Fields, rows, menus items and small cards.
pub const RADIUS_MD: Pixels = px(10.0);
/// Lists, panels, popovers and dialogs.
pub const RADIUS_LG: Pixels = px(14.0);
pub const RADIUS_PILL: Pixels = px(999.0);
/// Left corners of the `canvas` work area where it meets `chrome` (the app sidebar).
pub const RADIUS_WORK: Pixels = px(12.0);
/// The ends of thin data marks (chart bars, legend keys, meter fills, playheads), never a
/// component.
pub const RADIUS_MARK: Pixels = px(2.0);

/// Icon sizes: beside a secondary line, in buttons and rows, in navigation.
pub const ICON_SM: Pixels = px(12.0);
pub const ICON_MD: Pixels = px(14.0);
pub const ICON_LG: Pixels = px(16.0);
/// A glyph standing in for a logo or picture inside a tile (a provider without a logo, a video
/// without a frame). Sized with the pictures it replaces, like avatars, not with icons.
pub const ICON_TILE: Pixels = px(20.0);

/// Control heights, one per [`ControlSize`]: `sm` 24 in rows and toolbars, `md` 32 in forms,
/// dialogs and standalone actions. Nothing sits between them.
pub const CONTROL_HEIGHT_SM: Pixels = px(24.0);
pub const CONTROL_HEIGHT_MD: Pixels = px(32.0);

/// The two sizes every control comes in (`DESIGN_RULES.md` "Sizes"): buttons, icon buttons,
/// fields, selects and segmented controls share height, corner, text and inset at each size.
/// The place picks the size, never the control: `Md` in forms, dialogs, empty states and
/// standalone actions; `Sm` inside list rows, toolbars, inspectors and cards. A row never
/// mixes the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlSize {
    Sm,
    Md,
}

impl ControlSize {
    pub const fn height(self) -> Pixels {
        match self {
            Self::Sm => CONTROL_HEIGHT_SM,
            Self::Md => CONTROL_HEIGHT_MD,
        }
    }

    /// Corner of a control at this size: a quarter of its height, so both sizes keep one shape.
    pub const fn radius(self) -> Pixels {
        match self {
            Self::Sm => RADIUS_SM,
            Self::Md => RADIUS_CONTROL,
        }
    }

    pub const fn text(self) -> Pixels {
        match self {
            Self::Sm => TYPE_MICRO,
            Self::Md => TYPE_SECONDARY,
        }
    }

    /// Side inset of a labelled button.
    pub const fn button_inset(self) -> Pixels {
        match self {
            Self::Sm => px(10.0),
            Self::Md => px(14.0),
        }
    }

    /// `gpui_component`'s size whose icon and spinner match this one (heights are set apart).
    fn component(self) -> Size {
        match self {
            Self::Sm => Size::XSmall,
            Self::Md => Size::Small,
        }
    }
}
/// The gap between a segmented track and the chips inside it.
const SEGMENT_INSET: Pixels = px(2.0);
const FIELD_INSET: Pixels = px(8.0);

/// Ease-out transition ladder: hover, press, switch, tick · panels · sheets.
pub const MOTION_FAST: Duration = Duration::from_millis(150);
pub const MOTION_PANEL: Duration = Duration::from_millis(200);
pub const MOTION_SHEET: Duration = Duration::from_millis(300);
/// How far a dialog settles while it fades in (and rises back while it fades out): enough to
/// read as the layer arriving, short enough to stay calm.
pub const DIALOG_TRAVEL: Pixels = px(12.0);
/// The window's rem: `gpui_component::Root` sets it from `theme.font_size`.
const ROOT_REM: Pixels = px(16.0);
/// How long a success note ("Signed in", "Copied") stays before it hides itself. Errors stay
/// until the next action, because they ask the user to do something.
pub const NOTE_HIDE_AFTER: Duration = Duration::from_secs(4);

/// Type scale in points/pixels (`DESIGN.md` §4).
pub const TYPE_HEADING: Pixels = px(24.0);
pub const TYPE_TITLE: Pixels = px(20.0);
pub const TYPE_HEADLINE: Pixels = px(15.0);
pub const TYPE_BODY: Pixels = px(14.0);
pub const TYPE_SECONDARY: Pixels = px(13.0);
pub const TYPE_MICRO: Pixels = px(12.0);
pub const TYPE_EYEBROW: Pixels = px(11.0);

/// The line a UI text size sits on (labels, titles, rows, tags, one-line notes).
pub fn line_height(size: Pixels) -> Pixels {
    match f32::from(size).round() as u32 {
        0..=11 => px(14.0),
        12 => px(16.0),
        13 => px(18.0),
        14 | 15 => px(20.0),
        20 => px(26.0),
        24 => px(30.0),
        other => px((other as f32 * 1.3).round()),
    }
}

/// The line of text read as paragraphs (messages, descriptions, quotes, code): one and a half
/// times the size, so long text breathes like the chat transcript.
pub fn prose_line_height(size: Pixels) -> Pixels {
    px((f32::from(size) * 1.5).round())
}

/// Sets a text size together with its line, so no view picks line heights by hand.
pub trait TypeScale: Styled + Sized {
    /// UI text: one of the `TYPE_*` sizes on [`line_height`].
    fn type_size(self, size: Pixels) -> Self {
        self.text_size(size).line_height(line_height(size))
    }

    /// Paragraph text: one of the `TYPE_*` sizes on [`prose_line_height`].
    fn prose_size(self, size: Pixels) -> Self {
        self.text_size(size).line_height(prose_line_height(size))
    }

    /// Tabular figures (`tnum`) alongside RushDino's UI OpenType features, for aligned numbers.
    fn tabular_nums(self) -> Self {
        self.font_features(crate::fonts::ui_tabular_features())
    }
}

impl<T: Styled> TypeScale for T {}

/// Maximum width of a chat bubble: `80%` of the column it sits in, however narrow.
pub const BUBBLE_MAX_SHARE: f32 = 0.8;

/// 8-color chart palette. Fields are named for their hue; `indigo` matches the app accent.
/// Adjacent slots slate, mist, indigo, magenta and green pass the dataviz validator
/// (CVD ΔE >= 8, normal-vision ΔE >= 15) on `surface` in both themes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Series {
    pub slate: Hsla,
    pub mist: Hsla,
    pub indigo: Hsla,
    pub magenta: Hsla,
    pub green: Hsla,
    pub amber: Hsla,
    pub pink: Hsla,
    pub grey: Hsla,
}

impl Series {
    pub const fn dark_hex() -> [u32; 8] {
        [
            0x8FAAD0, 0x50627A, 0x858DFF, 0xD96BC2, 0x00BA69, 0xE28600, 0xFF6463, 0x8D8D8D,
        ]
    }

    pub const fn light_hex() -> [u32; 8] {
        [
            0x4C6D96, 0x93A7BF, 0x4F46E5, 0xB4379A, 0x006A3B, 0x884A00, 0xAF1B2C, 0x7E7E7E,
        ]
    }

    pub fn dark() -> Self {
        Self::from_hex(Self::dark_hex())
    }

    pub fn light() -> Self {
        Self::from_hex(Self::light_hex())
    }

    fn from_hex(values: [u32; 8]) -> Self {
        let [slate, mist, indigo, magenta, green, amber, pink, grey] = values.map(hex);
        Self {
            slate,
            mist,
            indigo,
            magenta,
            green,
            amber,
            pink,
            grey,
        }
    }
}

/// Stored IDs keep their original order for seeded bot identities. Their visual
/// fills identify bots on the neutral roster surfaces in both appearances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotAvatarColorSpec {
    pub id: &'static str,
    light: u32,
    dark: u32,
    skin: u32,
}

impl BotAvatarColorSpec {
    const fn new(id: &'static str, light: u32, dark: u32, skin: u32) -> Self {
        Self {
            id,
            light,
            dark,
            skin,
        }
    }

    /// The base material before studio lighting. Lift it slightly on dark surfaces.
    pub fn skin(self, is_dark: bool) -> u32 {
        if is_dark {
            let lift = |channel: u32| channel + (255 - channel) / 10;
            lift(self.skin >> 16) << 16 | lift(self.skin >> 8 & 255) << 8 | lift(self.skin & 255)
        } else {
            self.skin
        }
    }

    pub fn paint(self, is_dark: bool) -> AvatarPaint {
        AvatarPaint {
            fill: if is_dark { self.dark } else { self.light },
            on_fill: if is_dark { 0x000000 } else { 0xFFFFFF },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvatarPaint {
    pub fill: u32,
    pub on_fill: u32,
}

const LINEAR_PRIMARY: u32 = 0x5E6AD2;
const LINEAR_SURFACE_3: u32 = 0x18191A;
const LINEAR_INVERSE_SURFACE_1: u32 = 0xF5F6F6;

pub const BOT_AVATAR_COLORS: [BotAvatarColorSpec; 16] = [
    BotAvatarColorSpec::new("ink", 0x343642, 0x787988, 0x646884),
    BotAvatarColorSpec::new("brown", 0x935F45, 0xCD9476, 0xC38661),
    BotAvatarColorSpec::new("red", 0xC14E55, 0xED7B80, 0xF36162),
    BotAvatarColorSpec::new("orange", 0xAF602E, 0xE99856, 0xFA9246),
    BotAvatarColorSpec::new("amber", 0x957014, 0xE1BB55, 0xF9BB39),
    BotAvatarColorSpec::new("green", 0x3C8356, 0x76C28E, 0x5DC18C),
    BotAvatarColorSpec::new("turquoise", 0x228284, 0x59BAB9, 0x39BABD),
    BotAvatarColorSpec::new("blue", LINEAR_PRIMARY, 0x5F6BD3, 0x6584FF),
    BotAvatarColorSpec::new("purple", 0x8659B7, 0xB692D9, 0xAC7BE8),
    BotAvatarColorSpec::new("pink", 0xB65385, 0xE68CB5, 0xED7FAF),
    BotAvatarColorSpec::new("grey", 0x697689, 0x9BABBD, 0x889BB8),
    BotAvatarColorSpec::new("cream", 0x867356, 0xE0CFAA, 0xE9C88F),
    BotAvatarColorSpec::new("lime", 0x627B28, 0xB1CB63, 0xA6CC43),
    BotAvatarColorSpec::new("sky", 0x2678A1, 0x69BCE8, 0x41B5F1),
    BotAvatarColorSpec::new("plum", 0x954790, 0xDD83D3, 0xB64CA9),
    BotAvatarColorSpec::new("coral", 0xB25341, 0xFF967D, 0xFF896E),
];

/// RushDino semantic palette (`DESIGN.md`); this file is the only source of design tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RushTheme {
    pub preference: AppearancePreference,
    pub is_dark: bool,
    /// macOS vibrancy is on: the `chrome` frame is a tint over the blurred desktop.
    pub chrome_vibrant: bool,

    pub chrome: Hsla,
    pub canvas: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub sunken: Hsla,
    pub item: Hsla,
    pub item_raised: Hsla,
    pub fill: Hsla,
    pub selection: Hsla,
    /// Tonal face of neutral controls (Secondary buttons, segmented tracks): a tint of `text`,
    /// so it reads one step darker (lighter in dark mode) than whatever surface it sits on.
    pub tonal: Hsla,
    pub tonal_hover: Hsla,
    pub tonal_press: Hsla,
    /// The chosen segment of a segmented control, drawn over the `tonal` track: it must read a step
    /// above the track. Light: opaque `raised`. Dark: a stronger tint of `text`, so it lifts above
    /// the track on any surface (an opaque `raised` sank below the track on cards and dialogs).
    pub segment_selected: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,

    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_subtle: Hsla,
    pub icon: Hsla,

    pub hair: Hsla,
    pub hair2: Hsla,

    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_press: Hsla,

    pub accent: Hsla,
    pub on_accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_text: Hsla,
    pub accent_surface: Hsla,

    pub user_bubble: Hsla,
    pub on_user_bubble: Hsla,

    pub attention: Hsla,
    pub on_attention: Hsla,
    pub attention_surface: Hsla,
    pub attention_fill: Hsla,

    pub success: Hsla,
    pub success_fill: Hsla,
    pub success_surface: Hsla,

    pub danger: Hsla,
    pub danger_surface: Hsla,
    /// Solid face of the `md` destructive action (white label), with its hover and press.
    pub danger_fill: Hsla,
    pub danger_fill_hover: Hsla,
    pub danger_fill_press: Hsla,

    pub syntax_keyword: Hsla,
    pub syntax_string: Hsla,
    pub syntax_number: Hsla,

    pub series: Series,
}

impl Global for RushTheme {}

/// Convenience accessor for `cx.rush_theme()`.
pub trait ActiveRushTheme {
    fn rush_theme(&self) -> &RushTheme;
}

impl ActiveRushTheme for App {
    #[inline(always)]
    fn rush_theme(&self) -> &RushTheme {
        RushTheme::global(self)
    }
}

#[inline]
#[allow(clippy::disallowed_methods)] // Canonical token constructor inside theme.rs.
pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

impl RushTheme {
    /// Surface and selection ring for the avatar picker popover.
    pub fn bot_avatar_picker(self) -> Self {
        let raised = if self.is_dark {
            LINEAR_SURFACE_3
        } else {
            LINEAR_INVERSE_SURFACE_1
        };
        Self {
            raised: hex(raised),
            accent: hex(LINEAR_PRIMARY),
            ..self
        }
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn dark() -> Self {
        let text = hex(0xF5F5F5);
        // Indigo: primary actions and the state/focus accent share it.
        let indigo = hex(0x5B5BD6);
        let indigo_hover = hex(0x6461DE);
        let attention = hex(0xF19D2C);
        let success = hex(0x00BA69);
        Self {
            preference: AppearancePreference::Dark,
            is_dark: true,
            chrome_vibrant: false,

            chrome: hex(0x0E0E0E),
            canvas: hex(0x141414),
            surface: hex(0x1F1F1F),
            raised: hex(0x262626),
            sunken: hex(0x0E0E0E),
            item: hex(0x1F1F1F),
            item_raised: hex(0x292929),
            fill: hex(0x2A2A2A),
            selection: hex(0x2C2C2C),
            tonal: text.alpha(0.08),
            tonal_hover: text.alpha(0.12),
            tonal_press: text.alpha(0.16),
            segment_selected: text.alpha(0.14),
            border: hex(0x2E2E2E),
            border_strong: hex(0x444444),

            text,
            text_muted: hex(0xA8A8A8),
            text_subtle: hex(0x969696),
            icon: hex(0x8D8D8D),

            hair: text.alpha(0.09),
            hair2: text.alpha(0.15),

            primary: indigo,
            on_primary: hex(0xFFFFFF),
            primary_hover: indigo_hover,
            primary_press: hex(0x4949B9),

            accent: indigo,
            on_accent: hex(0xFFFFFF),
            accent_hover: indigo_hover,
            accent_text: hex(0x8B93FF),
            accent_surface: hex(0x1D1E3D),

            user_bubble: hex(0x292A52),
            on_user_bubble: text,

            attention,
            on_attention: hex(0x141414),
            attention_surface: hex(0x37270F),
            attention_fill: attention,

            success,
            success_fill: success,
            success_surface: hex(0x0F3022),

            danger: hex(0xFF8080),
            danger_surface: hex(0x3D2121),
            danger_fill: hex(0xD12F3A),
            danger_fill_hover: hex(0xD43A45),
            danger_fill_press: hex(0xB4232D),

            syntax_keyword: hex(0xA582FF),
            syntax_string: success,
            syntax_number: attention,

            series: Series::dark(),
        }
    }

    pub fn light() -> Self {
        let text = hex(0x1C1C1C);
        // Indigo: primary actions and the state/focus accent share it.
        let indigo = hex(0x4F46E5);
        let indigo_hover = hex(0x4338CA);
        let attention = hex(0x884A00);
        let success = hex(0x006A3B);
        Self {
            preference: AppearancePreference::Light,
            is_dark: false,
            chrome_vibrant: false,

            chrome: hex(0xF5F5F5),
            canvas: hex(0xFFFFFF),
            surface: hex(0xFFFFFF),
            raised: hex(0xFFFFFF),
            sunken: hex(0xF9F9F9),
            item: hex(0xF5F5F7),
            item_raised: hex(0xFFFFFF),
            fill: hex(0xECECEC),
            selection: hex(0xE6E6EE),
            tonal: text.alpha(0.06),
            tonal_hover: text.alpha(0.1),
            tonal_press: text.alpha(0.14),
            segment_selected: hex(0xFFFFFF),
            border: hex(0xE6E6EA),
            border_strong: hex(0xC6C6C6),

            text,
            text_muted: hex(0x5F5F5F),
            text_subtle: hex(0x656569),
            icon: hex(0x7E7E7E),

            hair: text.alpha(0.09),
            hair2: text.alpha(0.15),

            primary: indigo,
            on_primary: hex(0xFFFFFF),
            primary_hover: indigo_hover,
            primary_press: hex(0x3730A3),

            accent: indigo,
            on_accent: hex(0xFFFFFF),
            accent_hover: indigo_hover,
            accent_text: indigo,
            accent_surface: hex(0xEEF0FE),

            user_bubble: indigo,
            on_user_bubble: hex(0xFFFFFF),

            attention,
            on_attention: hex(0xFFFFFF),
            attention_surface: hex(0xF2EADE),
            attention_fill: hex(0xAA6300),

            success,
            success_fill: hex(0x00854A),
            success_surface: hex(0xDEEEE7),

            danger: hex(0xAF1B2C),
            danger_surface: hex(0xF6E3E4),
            danger_fill: hex(0xC9253A),
            danger_fill_hover: hex(0xB01F32),
            danger_fill_press: hex(0x951A2A),

            syntax_keyword: hex(0x7547D0),
            syntax_string: success,
            syntax_number: attention,

            series: Series::light(),
        }
    }

    /// `shadowControl` (web `--elevation-control`): the chosen segment only.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_control(&self) -> Vec<BoxShadow> {
        let alpha = if self.is_dark { 0.24 } else { 0.06 };
        vec![BoxShadow::new(px(0.0), px(1.0), gpui::black().opacity(alpha)).blur_radius(px(2.0))]
    }

    /// Secondary button faces at rest, hover and press. Light: a raised white face with an edge
    /// and a 1px drop ([`Self::shadow_button`]), so it reads as a control on the canvas and on
    /// grey item rows alike. Dark: the `tonal` tint, one step lighter than any surface.
    pub fn secondary_faces(&self) -> (Hsla, Hsla, Hsla) {
        if self.is_dark {
            (self.tonal, self.tonal_hover, self.tonal_press)
        } else {
            (
                self.raised,
                self.raised.blend(self.text.alpha(0.04)),
                self.raised.blend(self.text.alpha(0.08)),
            )
        }
    }

    /// The edge of a Secondary button: enough to draw its shape on a white surface.
    pub fn secondary_edge(&self) -> Hsla {
        if self.is_dark {
            self.text.alpha(0.08)
        } else {
            self.text.alpha(0.14)
        }
    }

    /// The short drop under a raised button (Primary, Secondary, the solid destructive): the
    /// button sits one step above its surface. Ghost and disabled buttons stay flat.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_button(&self, tint: Hsla) -> Vec<BoxShadow> {
        let (alpha, blur) = if self.is_dark {
            (0.32, 2.0)
        } else {
            (0.10, 2.0)
        };
        vec![BoxShadow::new(px(0.0), px(1.0), tint.opacity(alpha)).blur_radius(px(blur))]
    }

    /// Close, diffuse shadow where the main work area meets the window frame.
    #[allow(clippy::disallowed_methods)] // Canonical panel elevation token.
    pub fn shadow_panel(&self) -> Vec<BoxShadow> {
        let alpha = if self.is_dark { 0.03 } else { 0.012 };
        vec![BoxShadow::new(px(0.0), px(0.0), gpui::black().opacity(alpha)).blur_radius(px(8.0))]
    }

    /// The main canvas beside a page sidebar, including its rounded edge against the frame.
    pub fn work_panel<T: Styled>(&self, panel: T) -> T {
        panel
            .bg(self.canvas)
            .rounded_tl(RADIUS_WORK)
            .rounded_bl(RADIUS_WORK)
            .shadow(self.shadow_panel())
    }

    /// Match gpui-component's built-in dialog_shadow at full visibility.
    /// A dialog paints its own border and animated drop, so only popovers need the ring here.
    #[allow(clippy::disallowed_methods)]
    pub fn shadow_float(&self) -> Vec<BoxShadow> {
        let ink = gpui::black().opacity(0.10);
        vec![
            BoxShadow::new(px(0.0), px(20.0), ink)
                .blur_radius(px(25.0))
                .spread_radius(px(-5.0)),
            BoxShadow::new(px(0.0), px(8.0), ink)
                .blur_radius(px(10.0))
                .spread_radius(px(-6.0)),
            BoxShadow::new(px(0.0), px(0.0), self.float_ring()).spread_radius(px(1.0)),
        ]
    }

    /// The 1px ring `shadowFloat` draws around a floating layer, for shapes that must continue
    /// it (a popover's pointer).
    pub fn float_ring(&self) -> Hsla {
        if self.is_dark {
            gpui::white().opacity(0.07)
        } else {
            gpui::black().opacity(0.06)
        }
    }

    /// Resting face of a field or select: `gpui_component`'s input background for this palette
    /// (`canvas` in light, a `hairStrong` tint in dark).
    pub fn field_face(&self) -> Hsla {
        if self.is_dark {
            self.hair2.mix_oklab(gpui::transparent_black(), 0.3)
        } else {
            self.canvas
        }
    }

    /// Fill of the window frame (header row, app sidebar): `chrome`, or its tint when
    /// macOS vibrancy is on. Only the shell root paints it, once.
    pub fn chrome_frame(&self) -> Hsla {
        if self.chrome_vibrant {
            self.chrome
                .alpha(crate::vibrancy::chrome_tint_alpha(self.is_dark))
        } else {
            self.chrome
        }
    }

    pub fn for_mode(is_dark: bool, preference: AppearancePreference) -> Self {
        let mut theme = if is_dark { Self::dark() } else { Self::light() };
        theme.preference = preference;
        theme
    }

    /// Projects RushDino tokens onto `gpui_component::ThemeColor`.
    ///
    /// Note: in `gpui_component`, `ThemeColor::accent` is used for neutral hover fills
    /// (MenuItem, ListItem, Ghost buttons), whereas RushDino's indigo signal maps to
    /// `info`, `progress_bar`, and `link`.
    pub fn apply_to_component_colors(&self, c: &mut ThemeColor) {
        c.background = self.canvas;
        c.foreground = self.text;
        c.muted = self.fill;
        // Soften light-mode input placeholders and muted component chrome while keeping >= 4.5:1
        // contrast on both `canvas` (#FFFFFF, 5.07:1) and `item` (#F5F5F7, 4.66:1).
        c.muted_foreground = if self.is_dark {
            self.text_muted
        } else {
            hex(0x6E6E73)
        };
        c.border = self.border;
        // Field ring is `hairStrong` (web `border-hair-strong`).
        c.input = self.hair2;
        c.ring = self.accent_text;
        c.caret = self.primary;
        c.selection = self.accent.alpha(0.25);

        // Neutral hover/selection accent for gpui-component lists, menus, and ghost buttons.
        c.accent = self.fill;
        c.accent_foreground = self.text;

        c.accordion = self.canvas;
        c.group_box = self.item;
        c.group_box_foreground = self.text;
        c.description_list_label = self.item;
        c.description_list_label_foreground = self.text_muted;

        // Primary action: indigo fill, white label.
        c.primary = self.primary;
        c.primary_foreground = self.on_primary;
        c.primary_hover = self.primary_hover;
        c.primary_active = self.primary_press;

        // Secondary tonal surface.
        c.secondary = self.fill;
        // Web `--secondary-foreground` is `--muted-foreground`; Ghost buttons read muted.
        c.secondary_foreground = self.text_muted;
        c.secondary_hover = self.selection;
        c.secondary_active = self.selection;

        // Default button: `surface` face, `hairStrong` ring via `input` (plain `Button::new` only).
        c.button = self.surface;
        c.button_foreground = self.text;
        c.button_hover = self.fill;
        c.button_active = self.selection;

        c.button_primary = self.primary;
        c.button_primary_foreground = self.on_primary;
        c.button_primary_hover = self.primary_hover;
        c.button_primary_active = self.primary_press;

        // RushDino Secondary: a tonal face with no ring, so every button kind is a solid shape.
        let (secondary, secondary_hover, secondary_press) = self.secondary_faces();
        c.button_secondary = secondary;
        c.button_secondary_foreground = self.text;
        c.button_secondary_hover = secondary_hover;
        c.button_secondary_active = secondary_press;

        // Semantic statuses & tinted buttons.
        c.info = self.accent;
        c.info_foreground = self.on_accent;
        c.info_hover = self.accent_hover;
        c.info_active = self.primary_press;
        c.button_info = self.accent_surface;
        c.button_info_foreground = self.accent_text;
        c.button_info_hover = self.accent_surface.blend(self.accent.alpha(0.06));
        c.button_info_active = self.accent_surface.blend(self.accent.alpha(0.11));

        c.warning = self.attention;
        c.warning_foreground = self.on_attention;
        c.warning_hover = self.attention;
        c.warning_active = self.attention;
        c.button_warning = self.attention_surface;
        c.button_warning_foreground = self.attention;
        c.button_warning_hover = self.attention_surface.blend(self.attention.alpha(0.06));
        c.button_warning_active = self.attention_surface.blend(self.attention.alpha(0.11));

        c.success = self.success;
        c.success_foreground = self.on_accent;
        c.success_hover = self.success;
        c.success_active = self.success;
        c.button_success = self.success_surface;
        c.button_success_foreground = self.success;
        c.button_success_hover = self.success_surface.blend(self.success.alpha(0.06));
        c.button_success_active = self.success_surface.blend(self.success.alpha(0.11));

        c.danger = self.danger;
        c.danger_foreground = self.on_accent;
        c.danger_hover = self.danger;
        c.danger_active = self.danger;
        c.button_danger = self.danger_surface;
        c.button_danger_foreground = self.danger;
        c.button_danger_hover = self.danger_surface.blend(self.danger.alpha(0.06));
        c.button_danger_active = self.danger_surface.blend(self.danger.alpha(0.11));

        // Lists & tables.
        c.list = self.canvas;
        c.list_even = self.canvas;
        c.list_head = self.canvas;
        c.list_hover = self.fill;
        c.list_active = self.selection;
        c.list_active_border = self.hair2;
        c.list_highlight_foreground = self.accent_text;

        c.table = self.canvas;
        c.table_even = self.canvas;
        c.table_head = self.canvas;
        c.table_head_foreground = self.text_subtle;
        c.table_foot = self.canvas;
        c.table_foot_foreground = self.text_subtle;
        c.table_hover = self.fill;
        c.table_active = self.selection;
        c.table_active_border = self.hair2;
        c.table_row_border = self.hair;

        // Popovers, sidebar, titlebar, tabs, controls.
        c.popover = self.raised;
        c.popover_foreground = self.text;

        c.sidebar = self.chrome;
        c.sidebar_foreground = self.text_muted;
        c.sidebar_accent = self.selection;
        c.sidebar_accent_foreground = self.text;
        c.sidebar_border = self.hair;
        c.sidebar_primary = self.primary;
        c.sidebar_primary_foreground = self.on_primary;

        c.title_bar = self.chrome;
        c.title_bar_border = self.hair;
        c.status_bar = self.chrome;
        c.status_bar_border = self.hair;

        c.tab = gpui::transparent_black();
        c.tab_foreground = self.text_muted;
        c.tab_active = self.canvas;
        c.tab_active_foreground = self.text;
        c.tab_bar = self.item;
        c.tab_bar_segmented = self.fill;

        c.progress_bar = self.accent;
        c.slider_bar = self.primary;
        c.slider_thumb = self.on_primary;
        c.switch = self.border_strong;
        c.switch_thumb = self.on_accent;
        c.skeleton = self.fill;

        c.link = self.accent_text;
        c.link_hover = self.accent_hover;
        c.link_active = self.accent;

        c.drag_border = self.accent;
        c.drop_target = self.accent.alpha(0.18);
        c.overlay = self.chrome.alpha(0.6);
        c.window_border = self.hair;

        c.scrollbar = gpui::transparent_black();
        c.scrollbar_thumb = self.border;
        c.scrollbar_thumb_hover = self.border_strong;

        c.chart_1 = self.series.slate;
        c.chart_2 = self.series.mist;
        c.chart_3 = self.series.indigo;
        c.chart_4 = self.series.magenta;
        c.chart_5 = self.series.green;
        c.chart_bullish = self.success;
        c.chart_bearish = self.danger;
        c.chart_grid = self.hair;

        c.red = self.danger;
        c.red_light = self.danger_surface;
        c.green = self.success;
        c.green_light = self.success_surface;
        c.blue = self.accent;
        c.blue_light = self.accent_surface;
        c.yellow = self.attention;
        c.yellow_light = self.attention_surface;
        c.magenta = self.series.magenta;
        c.magenta_light = self.series.magenta.alpha(0.2);
        c.cyan = self.series.mist;
        c.cyan_light = self.series.mist.alpha(0.2);
    }
}

/// Resolves whether a `WindowAppearance` represents dark mode.
pub fn is_dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Initializes RushDino's theme and syncs `gpui_component::Theme` to system appearance.
pub fn init_theme(cx: &mut App) {
    apply_appearance(AppearancePreference::System, None, cx);
}

/// Applies an appearance preference (`System`, `Light`, or `Dark`) to both `RushTheme`
/// and `gpui_component::Theme`, plus native window chrome appearance.
pub fn apply_appearance(
    preference: AppearancePreference,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let window_override = match preference {
        AppearancePreference::System => None,
        AppearancePreference::Light => Some(WindowAppearance::Light),
        AppearancePreference::Dark => Some(WindowAppearance::Dark),
    };
    cx.set_window_appearance(window_override);

    let is_dark = match preference {
        AppearancePreference::System => {
            let appearance = window
                .as_ref()
                .map(|w| w.appearance())
                .unwrap_or_else(|| cx.window_appearance());
            is_dark_appearance(appearance)
        }
        AppearancePreference::Light => false,
        AppearancePreference::Dark => true,
    };

    let mut rush = RushTheme::for_mode(is_dark, preference);
    rush.chrome_vibrant = crate::vibrancy::is_on(cx);
    cx.set_global(rush);

    let target_mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };

    // Switch base gpui-component mode first if needed so `Theme::update` won't overwrite our palette.
    if !cx.has_global::<ComponentTheme>() || ComponentTheme::global(cx).mode != target_mode {
        ComponentTheme::change(target_mode, None, cx);
    }

    ComponentTheme::update(cx, |theme| {
        rush.apply_to_component_colors(&mut theme.colors);
        theme.highlight_theme = Arc::new(build_highlight_theme(&rush, is_dark));
        theme.font_family = UI_FONT_FAMILY.into();
        theme.mono_font_family = MONO_FONT_FAMILY.into();
        // `gpui_component::Root` sets `window.set_rem_size(theme.font_size)`; keep the standard
        // 16px rem scale so all `rem`-based icons, buttons, and spacing render at natural size.
        theme.font_size = ROOT_REM;
        theme.mono_font_size = TYPE_SECONDARY;
        theme.radius = RADIUS_SM;
        theme.radius_lg = RADIUS_LG;
        theme.window_radius = px(16.0);
        theme.shadow = false;
        // Keep the thin focus outline without painting a bright band outside the control.
        theme.focus_ring = false;
        theme.motion = motion_tokens();
    });
}

/// `gpui_component` motion on the design ease-out ladder and critically damped (bounce-free)
/// springs. Durations the crate hard-codes are listed in `docs/tech-debt.md`.
pub fn motion_tokens() -> MotionTokens {
    let mut motion = MotionTokens::default();
    motion.duration_fast = MOTION_FAST;
    motion.duration_normal = MOTION_PANEL;
    motion.duration_slow = MOTION_SHEET;
    motion.easing_exit = Easing::EaseOut;
    // Checkbox ticks, accordions and sliders.
    motion.spring_control = Spring::new(MOTION_FAST);
    // Switch thumbs and tab indicators travel in pixels; the default spring here overshoots.
    motion.spring_move = Spring::new(MOTION_FAST).with_epsilon(0.1);
    // `distance_short` is the dialog's settle; the crate's 4px read as no motion at all.
    let travel = f32::from(DIALOG_TRAVEL) / f32::from(ROOT_REM);
    motion.distance_short = gpui::rems(travel);
    motion.distance_medium = gpui::rems(travel * 2.0);
    motion
}

/// Whether decorative motion runs: never in screenshot builds (a capture must not catch a
/// layer mid-way) and never while the system asks to reduce motion.
pub fn motion_allowed(cx: &App) -> bool {
    !cfg!(feature = "visual-snapshot") && !cx.reduce_motion()
}

/// Follows the system's Reduce Motion setting: GPUI animations, dialogs and the sidebar read
/// `cx.reduce_motion()`. macOS sends no change event GPUI forwards, so the app window re-reads
/// it with Reduce transparency (`vibrancy::refresh`) on every activation.
pub fn sync_reduce_motion(cx: &mut App) {
    cx.set_reduce_motion(system_reduces_motion());
}

#[cfg(target_os = "macos")]
fn system_reduces_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
fn system_reduces_motion() -> bool {
    false
}

/// How dialogs enter and leave: a 200ms ease-out fade with a [`DIALOG_TRAVEL`] settle
/// (`MOTION_PANEL`), skipped under Reduce Motion; none in screenshot builds, so captures never
/// catch a dialog mid-entrance.
pub fn dialog_entrance() -> DialogEntrance {
    if cfg!(feature = "visual-snapshot") {
        DialogEntrance::None
    } else {
        DialogEntrance::FadeSlide
    }
}

fn build_highlight_theme(
    rush: &RushTheme,
    dark: bool,
) -> gpui_component::highlighter::HighlightTheme {
    use gpui_component::highlighter::{HighlightTheme, ThemeStyle};

    let mut ht = if dark {
        (*HighlightTheme::default_dark()).clone()
    } else {
        (*HighlightTheme::default_light()).clone()
    };
    ht.name = if dark {
        "RushDino Dark".to_owned()
    } else {
        "RushDino Light".to_owned()
    };
    ht.style.editor_background = Some(rush.sunken);
    ht.style.editor_foreground = Some(rush.text);
    ht.style.editor_gutter_background = Some(rush.sunken);
    ht.style.editor_active_line = Some(rush.fill);
    ht.style.editor_line_number = Some(rush.text_subtle);
    ht.style.editor_active_line_number = Some(rush.text_muted);

    let set_color = |slot: &mut Option<ThemeStyle>, color: Hsla| {
        if let Some(style) = slot.as_mut() {
            style.color = Some(color);
        }
    };
    let s = &mut ht.style.syntax;
    for slot in [
        &mut s.keyword,
        &mut s.preproc,
        &mut s.tag,
        &mut s.variable_special,
    ] {
        set_color(slot, rush.syntax_keyword);
    }
    for slot in [
        &mut s.string,
        &mut s.string_escape,
        &mut s.string_regex,
        &mut s.string_special,
        &mut s.string_special_symbol,
    ] {
        set_color(slot, rush.syntax_string);
    }
    for slot in [&mut s.number, &mut s.boolean, &mut s.constant] {
        set_color(slot, rush.syntax_number);
    }
    for slot in [&mut s.comment, &mut s.comment_doc] {
        set_color(slot, rush.text_subtle);
    }
    for slot in [
        &mut s.function,
        &mut s.title,
        &mut s.link_uri,
        &mut s.link_text,
    ] {
        set_color(slot, rush.accent_text);
    }
    for slot in [
        &mut s.type_,
        &mut s.constructor,
        &mut s.enum_,
        &mut s.attribute,
        &mut s.label,
    ] {
        set_color(slot, rush.series.slate);
    }
    for slot in [&mut s.property, &mut s.variable, &mut s.primary] {
        set_color(slot, rush.text);
    }
    for slot in [
        &mut s.operator,
        &mut s.punctuation,
        &mut s.punctuation_bracket,
        &mut s.punctuation_delimiter,
        &mut s.punctuation_list_marker,
    ] {
        set_color(slot, rush.text_muted);
    }
    ht
}

/// Re-applies the theme when the OS appearance changes while preference is `System`.
pub fn sync_system_appearance(window: Option<&mut Window>, cx: &mut App) {
    let pref = cx
        .try_global::<RushTheme>()
        .map(|t| t.preference)
        .unwrap_or(AppearancePreference::System);
    if pref == AppearancePreference::System {
        apply_appearance(AppearancePreference::System, window, cx);
    }
}

// ---------------------------------------------------------------------------
// Shared UI primitives (DESIGN.md §3–4). They live here because `theme` is the
// only crate-visible module shared by chat, settings and spaces; they belong in
// a `crate::ui` module once one exists.
// ---------------------------------------------------------------------------

/// Outer content inset on each side of the work area, below any fixed toolbar.
pub fn page_content_padding(window: &Window) -> Pixels {
    if window.viewport_size().width < px(1100.0) {
        px(16.0)
    } else {
        px(24.0)
    }
}

/// Titles sharing a compact toolbar with window controls.
pub fn toolbar_title<T: Styled>(element: T) -> T {
    element
        .type_size(TYPE_HEADLINE)
        .font_weight(gpui::FontWeight::MEDIUM)
}

/// Standalone page titles above a reading or settings column.
pub fn page_title<T: Styled>(element: T) -> T {
    element
        .font_family(crate::fonts::DISPLAY_FONT_FAMILY)
        .type_size(TYPE_TITLE)
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Headings introducing a group of related items.
pub fn section_heading<T: Styled>(element: T) -> T {
    element
        .type_size(TYPE_SECONDARY)
        .font_weight(gpui::FontWeight::MEDIUM)
}

/// Height of list and palette rows.
pub const LIST_ROW_HEIGHT: Pixels = px(40.0);

/// A custom input frame. Reserve its edge at rest and paint it when the editor has focus.
#[derive(IntoElement)]
pub struct EmbeddedField<T: Styled + IntoElement + 'static> {
    frame: T,
    editor: AnyInputState,
}

impl<T: Styled + IntoElement + 'static> EmbeddedField<T> {
    pub fn new(frame: T, editor: impl Into<AnyInputState>) -> Self {
        Self {
            frame,
            editor: editor.into(),
        }
    }
}

impl<T: Styled + IntoElement + 'static> gpui::RenderOnce for EmbeddedField<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.editor.focus_handle(cx).is_focused(window);
        self.frame.border_1().when(focused, |frame| {
            frame.border_color(cx.rush_theme().accent_text)
        })
    }
}

/// A single-line field or select at a [`ControlSize`], with room for leading and trailing
/// controls.
pub fn field_sized<T: Styled + Sizable>(control: T, size: ControlSize) -> T {
    control
        .with_size(size.component())
        .h(size.height())
        .px(FIELD_INSET)
        .gap_1p5()
        .rounded(size.radius())
        .text_size(size.text())
}

/// Standard single-line field, `md`: forms and dialogs.
pub fn field_control<T: Styled + Sizable>(control: T) -> T {
    field_sized(control, ControlSize::Md)
}

/// The input owns the spacing on both sides of its search icon and clear button. `md`: a search
/// that heads a list or popover.
pub fn embedded_search(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    field_control(Input::new(editor))
        .appearance(false)
        .cleanable(true)
        .prefix(
            Icon::new(IconName::Search)
                .size(crate::theme::ICON_MD)
                .text_color(rush.icon),
        )
}

/// Single-line field or select, `sm` (24px, 12px text), for rows and toolbars of `sm` buttons.
pub fn field_control_sm<T: Styled + Sizable>(control: T) -> T {
    field_sized(control, ControlSize::Sm)
}

/// A dropdown inside a form, sized and faced like the fields beside it (`md`, `field_face`,
/// `hair2` edge): its current choice, then a chevron at the end. Add `.dropdown_menu(..)`. A
/// menu in a toolbar or among `sm` buttons is [`select_button_sm`] or a ghost button instead.
pub fn select_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    select_sized(id, label, ControlSize::Md, rush)
}

/// [`select_button`] at `sm`, for a choice inside a row of `sm` controls.
pub fn select_button_sm(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    select_sized(id, label, ControlSize::Sm, rush)
}

fn select_sized(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    size: ControlSize,
    rush: &RushTheme,
) -> ThemeButton {
    field_sized(ThemeButton::select(id), size).child(
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .justify_between()
            .child(div().min_w_0().truncate().child(label.into()))
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(crate::theme::ICON_SM)
                    .text_color(rush.icon),
            ),
    )
}

/// Marks a field whose value stopped a save: its edge turns `danger`, focused or not, until the
/// next try. The message goes in an [`error_line`]; the edge only points at the field.
pub fn field_invalid<T: FieldControl>(control: T, invalid: bool, rush: &RushTheme) -> T {
    if invalid {
        control.keep_edge_on_focus().border_color(rush.danger)
    } else {
        control
    }
}

/// A field or select whose disabled flag the field helpers can set (each has its own inherent
/// `disabled`, not the shared `Disableable` trait).
pub trait FieldControl: Styled {
    fn set_disabled(self, disabled: bool) -> Self;

    /// Stops focus from repainting the edge, so a marked edge stays (see [`field_invalid`]).
    fn keep_edge_on_focus(self) -> Self
    where
        Self: Sized,
    {
        self
    }
}

impl FieldControl for Input {
    fn set_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }

    fn keep_edge_on_focus(self) -> Self {
        self.focus_bordered(false)
    }
}

impl FieldControl for Textarea {
    fn set_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

impl<D> FieldControl for Select<D>
where
    D: SelectDelegate + 'static,
    <D::Item as SelectItem>::Value: PartialEq + Clone,
{
    fn set_disabled(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
}

/// Disables a field or select the `DESIGN_RULES.md` way: it keeps its resting face and fades
/// whole to `DISABLED_OPACITY` (the crate would otherwise swap in its own faded colours).
pub fn field_disabled<T: FieldControl>(control: T, disabled: bool, rush: &RushTheme) -> T {
    let control = control.set_disabled(disabled);
    if disabled {
        control
            .bg(rush.field_face())
            .text_color(rush.text)
            .border_color(rush.hair2)
            .opacity(DISABLED_OPACITY)
    } else {
        control
    }
}

/// Dialog surface: `surfaceRaised` (the crate paints `canvas`). Use with [`dialog_entrance`].
pub fn dialog_surface<T: Styled>(dialog: T, rush: &RushTheme) -> T {
    dialog
        .bg(rush.raised)
        .border_color(rush.float_ring())
        .rounded(RADIUS_LG)
}

/// A form textarea shares the single-line text inset and grows to fit its rows.
pub fn field_area(editor: &Entity<TextareaState>) -> Div {
    area_frame(editor, style_field_area(Textarea::new(editor)))
}

/// [`field_area`] whose edge turns `danger` while `invalid` (see [`field_invalid`]).
pub fn field_area_invalid(editor: &Entity<TextareaState>, invalid: bool, rush: &RushTheme) -> Div {
    area_frame(
        editor,
        field_invalid(style_field_area(Textarea::new(editor)), invalid, rush),
    )
}

fn area_frame(editor: &Entity<TextareaState>, field: Textarea) -> Div {
    let editor = editor.clone();
    div()
        .w_full()
        .child(field)
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            // The editor places the caret. Its surrounding padding should also take focus.
            let input = editor.read(cx).presentation();
            if !input.is_disabled() {
                input.focus_handle().focus(window, cx);
            }
        })
}

fn style_field_area<T: Styled + Sizable>(control: T) -> T {
    // The small editor already insets its text horizontally and adds part of the vertical padding.
    control
        .small()
        .py(FIELD_INSET - Size::Small.input_py())
        .rounded(RADIUS_MD)
        .text_size(TYPE_SECONDARY)
}

/// Floating layer (popover, menu): `lg` corners on `surfaceRaised` with `shadowFloat`.
pub fn floating_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    surface
        .rounded(RADIUS_LG)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
}

/// Gives a labelled theme button its [`ControlSize`]: height, corner, text and side inset.
fn sized(button: ThemeButton, size: ControlSize) -> ThemeButton {
    button
        .with_size(size.component())
        .border_1()
        .h(size.height())
        .px(size.button_inset())
        .rounded(size.radius())
        .type_size(size.text())
}

// Buttons come in four kinds at two sizes (`DESIGN_RULES.md` "Sizes"). `*_button` is `sm`, for
// list rows, toolbars, inspectors and cards; `*_action` is `md`, for forms, dialog footers,
// empty states and standalone actions. Cancel is the ghost of the same size as its action.

/// Indigo Primary, `sm`. At most one primary per view.
pub fn primary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::primary(id), ControlSize::Sm)
}

/// Secondary, `sm`: the neutral raised face (`secondary_face`).
pub fn secondary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::secondary(id), ControlSize::Sm)
}

/// Ghost, `sm` (labelled): `textMuted`, `fill` hover, `selection` press.
pub fn ghost_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::ghost(id), ControlSize::Sm)
}

/// Destructive, `sm`: `danger` text on `dangerSurface`, for a removal offered inside a row.
pub fn destructive_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::danger(id), ControlSize::Sm)
}

/// Indigo Primary, `md`: the action of a form, a dialog footer or an empty state.
pub fn primary_action(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::primary(id), ControlSize::Md)
}

/// Secondary, `md`: a second choice beside a form's or dialog's action.
pub fn secondary_action(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::secondary(id), ControlSize::Md)
}

/// Ghost, `md`: Cancel in a form or dialog footer, as tall as the action beside it.
pub fn ghost_action(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::ghost(id), ControlSize::Md)
}

/// Destructive, `md`: solid `dangerFill` with white text, at the weight of a primary, for the
/// action that confirms a removal or anything that loses work.
pub fn destructive_action(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::danger_solid(id), ControlSize::Md)
}

/// The only opacity the UI uses for state: a disabled control's content.
pub const DISABLED_OPACITY: f32 = 0.45;

/// Square ghost icon button, `sm` (24px, `sm` corners, 14px icon). Add `.icon(..)` and, since it
/// has no label, `.tooltip(..)`.
pub fn icon_button(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id)
        .small()
        .size(CONTROL_HEIGHT_SM)
        .rounded(ControlSize::Sm.radius())
}

/// Square ghost icon button, `md` (32px): an icon-only action beside `md` buttons or fields.
pub fn icon_action(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id)
        .small()
        .size(CONTROL_HEIGHT_MD)
        .rounded(ControlSize::Md.radius())
}

/// The 20px icon button of a dense row: a tree's disclosure chevron, a message's trace link.
pub fn icon_button_xs(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id).xsmall().rounded(RADIUS_SM)
}

/// A compact action with the same description on hover and for screen readers.
pub fn action_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
) -> ThemeButton {
    let label = label.into();
    icon_button(id)
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// Navigation uses a single selection fill. Keep inactive destinations quieter than the page.
pub fn sidebar_row(id: impl Into<ElementId>, selected: bool, rush: &RushTheme) -> SmoothDiv {
    let rush = *rush;
    h_flex()
        .id(id)
        .w_full()
        .h(px(32.0))
        .flex_shrink_0()
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .type_size(TYPE_BODY)
        .text_color(rush.text_muted)
        .when(selected, |row| {
            row.bg(rush.selection)
                .text_color(rush.text)
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .smooth()
        .transition_bg()
        .transition_text()
        .when(!selected, |row| {
            row.hover_bg(rush.fill)
                .hover_text(rush.text)
                .active_bg(rush.selection)
        })
}

/// Section label above a list: Secondary 13/18, `textSubtle`, sentence case.
pub fn section_label(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    section_heading(div())
        .text_color(rush.text_subtle)
        .child(text.into())
}

/// Separate substantial records only. A single property needs no rule.
pub fn detail_list(rows: impl IntoIterator<Item = AnyElement>, rush: &RushTheme) -> Div {
    v_flex()
        .w_full()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(rush.hair))
                .child(row)
        }))
}

pub fn detail_heading(label: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .type_size(TYPE_BODY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(label.into())
}

/// A flat row with space for a leading icon, text and trailing controls.
pub fn list_row() -> Div {
    h_flex()
        .w_full()
        .min_h(LIST_ROW_HEIGHT)
        .py_2p5()
        .gap_3()
        .items_center()
}

/// Where a list row's name starts when a logo leads it: past the [`ICON_TILE`] logo and the
/// row's 12px gap.
pub const ROW_NAME_INSET: Pixels = px(32.0);

/// More of a list row under it, in the same item with no divider: an opened row's details, or
/// the one value the row takes in place (a code to paste back). It starts where the row's name
/// does. A field never goes in a row of its own: [`detail_list`] would rule it off like an item.
pub fn row_body() -> Div {
    v_flex().w_full().pl(ROW_NAME_INSET).pb_3()
}

/// Read-only property in a detail list.
pub fn kv_row(label: impl Into<SharedString>, value: impl IntoElement, rush: &RushTheme) -> Div {
    h_flex()
        .w_full()
        .min_h(LIST_ROW_HEIGHT)
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(TYPE_SECONDARY)
        .child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(label.into()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rush.text_muted)
                .child(value),
        )
}

/// Segmented control: a `tonal` track as tall as the controls beside it (`sm` 24 by default,
/// `.size(ControlSize::Md)` in a form or dialog) with 2px padding; the chosen segment sits on
/// `segment_selected` with a `hair` ring and `shadowControl`. One tab stop; arrows, Home and End
/// choose a segment.
pub fn segmented_control<T: Copy + PartialEq + 'static, L: Clone + Into<SharedString>>(
    id_prefix: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    segmented(id_prefix, options, selected, rush, on_select).into_any_element()
}

/// [`segmented_control`] as a builder, for a control that can be disabled.
pub fn segmented<T: Copy + PartialEq + 'static, L: Clone + Into<SharedString>>(
    id_prefix: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> SegmentedControl<T> {
    segmented_labeled(
        id_prefix,
        options
            .iter()
            .map(|(v, l)| (*v, l.clone().into()))
            .collect(),
        selected,
        rush,
        on_select,
    )
}

/// [`segmented`] with labels built at run time (for example a name and its count).
pub fn segmented_labeled<T: Copy + PartialEq + 'static>(
    id_prefix: impl Into<SharedString>,
    options: Vec<(T, SharedString)>,
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> SegmentedControl<T> {
    SegmentedControl {
        id_prefix: id_prefix.into(),
        options,
        selected,
        rush: *rush,
        disabled: false,
        fill: false,
        size: ControlSize::Sm,
        on_select: std::rc::Rc::new(on_select),
    }
}

/// The segment a key moves to from `current` among `len`, or `None` when the key does not move.
pub fn segment_key_target(len: usize, current: Option<usize>, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let target = match (key, current) {
        ("home", _) => 0,
        ("end", _) => last,
        ("left" | "up", Some(i)) => i.saturating_sub(1),
        ("right" | "down", Some(i)) => (i + 1).min(last),
        ("left" | "up" | "right" | "down", None) => 0,
        _ => return None,
    };
    (current != Some(target)).then_some(target)
}

type SegmentHandler<T> = std::rc::Rc<dyn Fn(T, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SegmentedControl<T: Copy + PartialEq + 'static> {
    id_prefix: SharedString,
    options: Vec<(T, SharedString)>,
    selected: T,
    rush: RushTheme,
    disabled: bool,
    fill: bool,
    size: ControlSize,
    on_select: SegmentHandler<T>,
}

impl<T: Copy + PartialEq + 'static> SegmentedControl<T> {
    /// Dimmed, not focusable, and clicks and keys do nothing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Spans the full width, splitting it evenly between the segments.
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// The track's [`ControlSize`]: `Md` among fields and `md` buttons, `Sm` (the default)
    /// in rows and toolbars.
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl<T: Copy + PartialEq + 'static> gpui::RenderOnce for SegmentedControl<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_component::ThemeStyled as _;

        let rush = self.rush;
        let disabled = self.disabled;
        let fill = self.fill;
        let size = self.size;
        let focus = window
            .use_keyed_state(ElementId::from(self.id_prefix.clone()), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        // Keep arrow keys active after a click, but only show the ring for keyboard input.
        let focus_visible =
            !disabled && window.last_input_was_keyboard() && focus.is_focused(window);
        let values: Vec<T> = self.options.iter().map(|(v, _)| *v).collect();
        let current = values.iter().position(|v| *v == self.selected);

        let mut track = h_flex()
            .id((self.id_prefix.clone(), usize::MAX))
            .items_center()
            .h(size.height())
            .p(SEGMENT_INSET)
            .gap(SEGMENT_INSET)
            .rounded(size.radius())
            .bg(rush.tonal)
            .when(fill, |this| this.w_full())
            .when(disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!disabled, |this| {
                let on_select = self.on_select.clone();
                let values = values.clone();
                this.track_focus(&focus.clone().tab_stop(true)).on_key_down(
                    move |event: &gpui::KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if let Some(next) = segment_key_target(values.len(), current, key) {
                            cx.stop_propagation();
                            on_select(values[next], window, cx);
                        }
                    },
                )
            })
            .when(focus_visible, |this| this.focus_ring_style(window, cx));

        for (idx, (value, label)) in self.options.into_iter().enumerate() {
            let is_selected = value == self.selected;
            let handler = self.on_select.clone();
            let focus = focus.clone();
            let seg_id = (self.id_prefix.clone(), idx);
            let seg = h_flex()
                .id(seg_id.clone())
                .items_center()
                .justify_center()
                .h(size.height() - SEGMENT_INSET * 2.0)
                .px(size.button_inset() - SEGMENT_INSET)
                .when(fill, |this| this.flex_1())
                .rounded(size.radius() - SEGMENT_INSET)
                .border_1()
                .type_size(size.text())
                .font_weight(gpui::FontWeight::MEDIUM)
                .bg(if is_selected {
                    rush.segment_selected
                } else {
                    gpui::transparent_black()
                })
                .border_color(if is_selected {
                    rush.hair
                } else {
                    gpui::transparent_black()
                })
                .text_color(if is_selected {
                    rush.text
                } else {
                    rush.text_muted
                })
                .when(is_selected, |this| this.shadow(rush.shadow_control()))
                .smooth()
                .transition_bg()
                .transition_border()
                .transition_text()
                .disabled(disabled)
                .when(!disabled, |this| {
                    this.cursor_pointer()
                        .when(!is_selected, |this| this.hover_text(rush.text))
                        .on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            handler(value, window, cx);
                        })
                })
                .child(label);
            track = track.child(seg);
        }

        if fill {
            return track.into_any_element();
        }
        // A column stretches its children across, which would spread the track over the full
        // width. The row around it keeps the track as wide as its segments wherever it sits.
        h_flex().child(track).into_any_element()
    }
}

#[cfg(test)]
#[path = "theme_tests.rs"]
mod theme_tests;
