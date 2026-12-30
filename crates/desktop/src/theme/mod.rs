use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, BoxShadow, Div, ElementId, Entity, Focusable as _, Global, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowAppearance, div, prelude::FluentBuilder as _,
    px, rgb,
};
use gpui_component::{
    Icon, IconName, Sizable, Size, Theme as ComponentTheme, ThemeColor, ThemeMode,
    ThemeStyled as _,
    color_picker::{ColorPickerState, ColorSelect},
    h_flex,
    input::{AnyInputState, Input, InputState, Textarea, TextareaState},
    select::{Select, SelectDelegate, SelectItem},
    v_flex,
};
use serde::{Deserialize, Serialize};

use crate::fonts::{MONO_FONT_FAMILY, UI_FONT_FAMILY};
use crate::vibrancy::Backdrop;

pub mod accent;
mod animation;
mod choices;
#[cfg(target_os = "macos")]
mod clear_window;
mod dialogs;
mod focus;
pub mod glass_box;
mod glass_button;
mod marks;
pub mod menu;
mod motion;
mod options;
mod placed;
pub mod popover;
mod sideways;
mod sliders;
mod stage;
mod states;
mod tables;
mod toolbar;
pub use animation::*;
pub use choices::*;
pub use dialogs::*;
pub use focus::*;
pub use glass_button::*;
pub use marks::*;
pub use motion::*;
pub use options::*;
pub use sideways::{Sideways, fade_below, left_below, on_surface};
pub use sliders::*;
pub use stage::*;
pub use states::*;
pub use tables::*;
pub use toolbar::*;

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

/// Corner radii: five for components, then one that is not a component's
/// corner. A container that wraps a rounded child with a gap uses the child's corner plus the
/// gap (the segmented track), so nested corners stay concentric.
/// Chips, swatches, check marks.
pub const RADIUS_SM: Pixels = px(6.0);
/// Rows, menu items and small cards.
pub const RADIUS_MD: Pixels = px(10.0);
/// Half of a one-row box to write in ([`capsule_field`]), which keeps it as the text grows.
pub const RADIUS_CAPSULE: Pixels = px(18.0);
/// Lists, panels, menus, hover cards and notes that pass; half of [`CONTROL_HEIGHT`], so a field
/// of several lines turns its corners like a control of one.
pub const RADIUS_LG: Pixels = px(14.0);
/// A sheet of its own over the page: a popover, a dialog, the "Needs you" list. Its corner turns
/// in step with the rows, fields and round buttons set into it.
pub const RADIUS_SHEET: Pixels = px(20.0);
/// What is round from end to end: buttons, fields, segmented controls and the capsules of a header
/// row, as macOS draws its controls of [`CONTROL_HEIGHT`]; tags, dots and portraits.
pub const RADIUS_PILL: Pixels = px(999.0);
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

/// The one control height (`DESIGN_RULES.md` "Controls"): every button, icon button, field,
/// select and segmented control is 28px tall, in a dialog footer, a toolbar or a list row alike.
/// Only frameless inline icons ([`icon_button_xs`]) are smaller, and in a header row the
/// controls stand on capsules a little taller ([`TOOLBAR_HEIGHT`]).
pub const CONTROL_HEIGHT: Pixels = px(28.0);
/// Side inset of a labelled button, clear of its round ends.
const BUTTON_INSET: Pixels = px(12.0);
/// Label size of buttons and segments, the one macOS gives its own controls.
const BUTTON_TEXT: Pixels = TYPE_SECONDARY;
/// Text size inside fields and selects: what people type and read back stays 13px.
const FIELD_TEXT: Pixels = TYPE_SECONDARY;

/// The gap between a segmented track and the chips inside it.
const SEGMENT_INSET: Pixels = px(2.0);
const FIELD_INSET: Pixels = px(10.0);
/// What a small editor of several lines leaves of [`FIELD_INSET`].
const AREA_INSET: Pixels = px(2.0);

/// The window's rem: `gpui_component::Root` sets it from `theme.font_size`.
const ROOT_REM: Pixels = px(16.0);
/// How long a success note ("Signed in", "Copied") stays before it hides itself. Errors stay
/// until the next action, because they ask the user to do something.
pub const NOTE_HIDE_AFTER: Duration = Duration::from_secs(4);

/// Type scale in points, the sizes of macOS's own text styles (Large Title, Title 1, Title 3,
/// Body, Callout, Subheadline); `type_size()` pairs each with its line height.
pub const TYPE_HEADING: Pixels = px(26.0);
pub const TYPE_TITLE: Pixels = px(22.0);
pub const TYPE_HEADLINE: Pixels = px(15.0);
/// What is read at length, a step above macOS's body: messages and documents.
pub const TYPE_BODY: Pixels = px(14.0);
/// macOS's body: controls, rows, forms.
pub const TYPE_SECONDARY: Pixels = px(13.0);
pub const TYPE_MICRO: Pixels = px(12.0);
pub const TYPE_EYEBROW: Pixels = px(11.0);

/// Editorial type for the document itself, shared by chat previews and reading windows.
pub const DOCUMENT_SERIF: &str = if cfg!(target_os = "macos") {
    "Georgia"
} else if cfg!(windows) {
    "Cambria"
} else {
    "DejaVu Serif"
};
pub const DOCUMENT_TITLE: Pixels = px(32.);
pub const DOCUMENT_BODY: Pixels = px(16.);

/// The line a UI text size sits on (labels, titles, rows, tags, one-line notes).
pub fn line_height(size: Pixels) -> Pixels {
    match f32::from(size).round() as u32 {
        0..=11 => px(14.0),
        12 => px(16.0),
        13 => px(18.0),
        14 | 15 => px(20.0),
        22 => px(26.0),
        26 => px(32.0),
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

    /// Text inside a drawing shown at `zoom`: a `TYPE_*` size and its line, scaled with it.
    fn zoomed_size(self, size: Pixels, zoom: f32) -> Self {
        self.text_size(size * zoom)
            .line_height(line_height(size) * zoom)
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

/// RushDino semantic palette; this file is the only source of design tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RushTheme {
    pub preference: AppearancePreference,
    pub is_dark: bool,
    /// What lies under the window's frame, which decides what the frame may paint.
    pub backdrop: Backdrop,
    /// A real page under the Metal view, never a simulated backdrop.
    pub native_toolbar: bool,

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

    /// At work right now: a state, so it keeps its colour whatever accent the user picked.
    pub live: Hsla,
    pub live_text: Hsla,
    pub live_surface: Hsla,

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
    /// Solid face of the destructive button (white label), with its hover and press.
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
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn dark() -> Self {
        let text = hex(0xF2F2F5);
        // The app's own accent, until the user picks one for the whole Mac (`accent`).
        let indigo = hex(0x5B5BD6);
        let indigo_hover = hex(0x6461DE);
        let attention = hex(0xF19D2C);
        let success = hex(0x00BA69);
        Self {
            preference: AppearancePreference::Dark,
            is_dark: true,
            backdrop: Backdrop::Opaque,
            native_toolbar: false,

            chrome: hex(0x0D0D10),
            canvas: hex(0x131316),
            surface: hex(0x1B1B20),
            raised: hex(0x222228),
            sunken: hex(0x0E0E11),
            item: hex(0x1B1B20),
            item_raised: hex(0x26262C),
            fill: hex(0x26262C),
            selection: hex(0x2A2A31),
            tonal: text.alpha(0.08),
            tonal_hover: text.alpha(0.12),
            tonal_press: text.alpha(0.16),
            segment_selected: text.alpha(0.14),
            border: hex(0x2A2A31),
            border_strong: hex(0x43434C),

            text,
            text_muted: hex(0xA5A5B0),
            text_subtle: hex(0x94949F),
            icon: hex(0x8C8C97),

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

            live: indigo,
            live_text: hex(0x8B93FF),
            live_surface: hex(0x1D1E3D),

            user_bubble: hex(0x292A52),
            on_user_bubble: text,

            attention,
            on_attention: hex(0x131316),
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
        let text = hex(0x1A1A20);
        // The app's own accent, until the user picks one for the whole Mac (`accent`).
        let indigo = hex(0x4F46E5);
        let indigo_hover = hex(0x4338CA);
        let attention = hex(0x884A00);
        let success = hex(0x006A3B);
        Self {
            preference: AppearancePreference::Light,
            is_dark: false,
            backdrop: Backdrop::Opaque,
            native_toolbar: false,

            chrome: hex(0xF5F5F8),
            canvas: hex(0xFFFFFF),
            surface: hex(0xFFFFFF),
            raised: hex(0xFFFFFF),
            sunken: hex(0xF9F9FB),
            item: hex(0xF6F6F9),
            item_raised: hex(0xFFFFFF),
            fill: hex(0xECECF1),
            selection: hex(0xE5E5ED),
            tonal: text.alpha(0.06),
            tonal_hover: text.alpha(0.1),
            tonal_press: text.alpha(0.14),
            segment_selected: hex(0xFFFFFF),
            border: hex(0xE8E8EE),
            border_strong: hex(0xC6C6CF),

            text,
            text_muted: hex(0x5B5B66),
            text_subtle: hex(0x63636E),
            icon: hex(0x7B7B87),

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

            live: indigo,
            live_text: indigo,
            live_surface: hex(0xEEF0FE),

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

    /// The same theme for what is drawn on a sheet of the system's glass (`crate::glass`), where
    /// nothing opaque may cover the sheet: faces are tints of the text, a field is a lighter
    /// pane, and quieter text is the text let through, so it follows what shines from behind
    /// instead of sinking into it. What floats over the sheet keeps its opaque `raised` face.
    pub fn on_glass(mut self) -> Self {
        let text = self.text;
        let [item, fill, selection, accent] = if self.is_dark {
            [0.06, 0.10, 0.16, 0.4]
        } else {
            [0.04, 0.07, 0.12, 0.2]
        };
        self.chrome = self.chrome.alpha(0.0);
        self.canvas = self.canvas.alpha(0.0);
        self.surface = if self.is_dark {
            text.alpha(0.09)
        } else {
            self.surface.alpha(0.6)
        };
        self.sunken = text.alpha(item);
        self.item = text.alpha(item);
        self.item_raised = self.surface;
        self.fill = text.alpha(fill);
        self.selection = text.alpha(selection);
        self.border = self.hair;
        self.border_strong = text.alpha(0.24);
        self.text_muted = text.alpha(0.86);
        self.text_subtle = text.alpha(0.8);
        self.icon = text.alpha(0.7);
        // What shines through takes contrast from the accent, so it moves towards the text.
        self.accent_text = self.accent_text.blend(text.alpha(accent));
        self
    }

    /// `shadowControl` (web `--elevation-control`): the chosen segment only.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_control(&self) -> Vec<BoxShadow> {
        let alpha = if self.is_dark { 0.24 } else { 0.06 };
        vec![BoxShadow::new(px(0.0), px(1.0), gpui::black().opacity(alpha)).blur_radius(px(2.0))]
    }

    /// A layer over the page (popover, menu, card): a 1px ring that keeps its edge crisp, a tight
    /// contact shadow and two wide ones that place it well above the page.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_float(&self) -> Vec<BoxShadow> {
        let ink = self.shadow_ink();
        let [contact, near, far] = if self.is_dark {
            [0.30, 0.28, 0.36]
        } else {
            [0.05, 0.07, 0.12]
        };
        vec![
            BoxShadow::new(px(0.0), px(1.0), ink.opacity(contact)).blur_radius(px(3.0)),
            BoxShadow::new(px(0.0), px(6.0), ink.opacity(near))
                .blur_radius(px(16.0))
                .spread_radius(px(-4.0)),
            BoxShadow::new(px(0.0), px(20.0), ink.opacity(far))
                .blur_radius(px(40.0))
                .spread_radius(px(-10.0)),
            BoxShadow::new(px(0.0), px(0.0), self.float_ring()).spread_radius(px(1.0)),
        ]
    }

    /// What floats just over the content it belongs to (the name pill above a conversation, "Jump
    /// to latest"): the same light as [`Self::shadow_float`], closer to the page and without its
    /// ring, since these draw their own edge.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_lift(&self) -> Vec<BoxShadow> {
        let ink = self.shadow_ink();
        let [contact, soft] = if self.is_dark {
            [0.24, 0.30]
        } else {
            [0.04, 0.07]
        };
        vec![
            BoxShadow::new(px(0.0), px(1.0), ink.opacity(contact)).blur_radius(px(2.0)),
            BoxShadow::new(px(0.0), px(6.0), ink.opacity(soft))
                .blur_radius(px(20.0))
                .spread_radius(px(-6.0)),
        ]
    }

    /// The chat box, which has no edge: all that parts it from the page is this, so it is denser
    /// than [`Self::shadow_lift`] close to the box, and wider.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_edgeless(&self) -> Vec<BoxShadow> {
        let ink = self.shadow_ink();
        let [contact, near, far] = if self.is_dark {
            [0.36, 0.28, 0.32]
        } else {
            [0.10, 0.06, 0.10]
        };
        vec![
            BoxShadow::new(px(0.0), px(0.5), ink.opacity(contact)).blur_radius(px(2.0)),
            BoxShadow::new(px(0.0), px(3.0), ink.opacity(near)).blur_radius(px(10.0)),
            BoxShadow::new(px(0.0), px(10.0), ink.opacity(far))
                .blur_radius(px(32.0))
                .spread_radius(px(-6.0)),
        ]
    }

    /// The soft light a bot's portrait gives off in its own `color`, painted behind the portrait
    /// as the shadow of a shape a little smaller than it.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn aura(&self, color: Hsla) -> Vec<BoxShadow> {
        let [core, spill] = if self.is_dark {
            [0.20, 0.12]
        } else {
            [0.22, 0.14]
        };
        vec![
            BoxShadow::new(px(0.0), px(0.0), color.opacity(core)).blur_radius(px(48.0)),
            BoxShadow::new(px(0.0), px(0.0), color.opacity(spill))
                .blur_radius(px(96.0))
                .spread_radius(px(24.0)),
        ]
    }

    /// Shadows are the text ink in light mode, so they stay in the neutrals' tint instead of
    /// greying the page; black in dark mode.
    fn shadow_ink(&self) -> Hsla {
        if self.is_dark {
            gpui::black()
        } else {
            self.text
        }
    }

    /// Behind a dialog: dims the page so the dialog is the brightest thing on screen.
    pub fn scrim(&self) -> Hsla {
        self.shadow_ink()
            .opacity(if self.is_dark { 0.55 } else { 0.28 })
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

    /// The face of everything a form fills in: the tint of a button at rest, so a field, a choice
    /// and a segmented control in one form are one family on any surface.
    pub fn field_face(&self) -> Hsla {
        self.tonal
    }

    /// The tint over the page behind the message under the pointer.
    pub fn message_hover(&self) -> Hsla {
        self.tonal.opacity(0.55)
    }

    /// Edge of whatever holds focus: a text field being typed in, or a control the keyboard is on.
    /// A neutral just strong enough to read (3:1 on every surface, light or dark), so typing in a field never
    /// looks like a selection or an alert.
    pub fn focus_edge(&self) -> Hsla {
        hex(0x84848F)
    }

    /// Fill of the window frame (header row, app sidebar): `chrome`, its tint over the blurred
    /// desktop, or nothing over glass. Only the shell root paints it, once.
    pub fn chrome_frame(&self) -> Hsla {
        match self.backdrop {
            Backdrop::Opaque => self.chrome,
            Backdrop::Blurred => self
                .chrome
                .alpha(crate::vibrancy::chrome_tint_alpha(self.is_dark)),
            Backdrop::Glass => self.chrome.alpha(0.0),
        }
    }

    /// The theme for what is drawn on the window's frame, the app sidebar above all: over glass
    /// it takes [`Self::on_glass`]'s colours. The `canvas` beside it keeps the plain theme.
    pub fn on_frame(self) -> Self {
        match self.backdrop {
            Backdrop::Glass => self.on_glass(),
            Backdrop::Opaque | Backdrop::Blurred => self,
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
        // Placeholders and muted component chrome: softer than muted text, and still 4.5:1 on a
        // field's face wherever the field stands.
        c.muted_foreground = if self.is_dark {
            self.text_muted
        } else {
            self.text_subtle
        };
        c.border = self.border;
        // Field ring is `hairStrong` (web `border-hair-strong`).
        c.input = self.hair2;
        c.ring = self.focus_edge();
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
        c.button_secondary = self.tonal;
        c.button_secondary_foreground = self.text;
        c.button_secondary_hover = self.tonal_hover;
        c.button_secondary_active = self.tonal_press;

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
        c.success_foreground = hex(0xFFFFFF);
        c.success_hover = self.success;
        c.success_active = self.success;
        c.button_success = self.success_surface;
        c.button_success_foreground = self.success;
        c.button_success_hover = self.success_surface.blend(self.success.alpha(0.06));
        c.button_success_active = self.success_surface.blend(self.success.alpha(0.11));

        c.danger = self.danger;
        c.danger_foreground = hex(0xFFFFFF);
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
        c.slider_thumb = hex(0xFFFFFF);
        c.switch = self.border_strong;
        c.switch_thumb = hex(0xFFFFFF);
        c.skeleton = self.fill;

        c.link = self.accent_text;
        c.link_hover = self.accent_hover;
        c.link_active = self.accent;

        c.drag_border = self.accent;
        c.drop_target = self.accent.alpha(0.18);
        c.overlay = self.scrim();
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
    if let Some(accent) = accent::current(cx) {
        rush = rush.with_accent(accent);
    }
    rush.backdrop = crate::vibrancy::current(cx);
    #[cfg(target_os = "macos")]
    {
        rush.native_toolbar = cx.has_global::<crate::toolbar_glass::Planes>();
    }
    cx.set_global(rush);
    crate::vibrancy::follow(is_dark, cx);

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
// Shared UI primitives. They live here because `theme` is the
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

/// The title of a page or a panel in its header row: text alone, never on a capsule.
pub fn toolbar_title<T: Styled>(element: T) -> T {
    element
        .type_size(TYPE_HEADLINE)
        .font_weight(gpui::FontWeight::SEMIBOLD)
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
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Height of list and palette rows.
pub const LIST_ROW_HEIGHT: Pixels = px(40.0);

/// A custom input frame. It reserves its edge at rest and paints it when the editor has focus.
#[derive(IntoElement)]
pub struct EmbeddedField<T: Styled + IntoElement + 'static> {
    frame: T,
    editor: AnyInputState,
    floating: bool,
}

impl<T: Styled + IntoElement + 'static> EmbeddedField<T> {
    pub fn new(frame: T, editor: impl Into<AnyInputState>) -> Self {
        Self {
            frame,
            editor: editor.into(),
            floating: false,
        }
    }

    /// For a field that floats over the content it writes into (the chat box): it has no edge,
    /// focused or not, and stands apart by [`RushTheme::shadow_edgeless`].
    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }
}

impl<T: Styled + IntoElement + 'static> gpui::RenderOnce for EmbeddedField<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if !self.floating {
            let focused = self.editor.focus_handle(cx).is_focused(window);
            return self
                .frame
                .border_1()
                .when(focused, |frame| frame.border_color(rush.focus_edge()))
                .into_any_element();
        }
        if glass_box::on_glass_box(window, cx) {
            // What light and shadow there is along its edge is the glass's own.
            let frame = self.frame.bg(gpui::transparent_black());
            return glass_box::cut_glass(frame, RADIUS_SHEET, window, cx);
        }
        self.frame.shadow(rush.shadow_edgeless()).into_any_element()
    }
}

/// The one-row box to write in on a small panel: a capsule set into its ground, without an edge
/// or a shadow. The caret says that it has the keyboard.
pub fn capsule_field<T: Styled>(frame: T, rush: &RushTheme) -> T {
    frame.rounded(RADIUS_CAPSULE).bg(rush.fill)
}

/// Standard single-line field, the one control size: forms, dialogs and inspectors alike. A
/// capsule like the controls beside it; an edge comes with focus only.
pub fn field_control<T: Styled + Sizable>(control: T, rush: &RushTheme) -> T {
    field_look(field_size(control), rush).rounded(RADIUS_PILL)
}

fn field_size<T: Styled + Sizable>(control: T) -> T {
    control
        .with_size(Size::Small)
        .h(CONTROL_HEIGHT)
        .px(FIELD_INSET)
        .gap_1p5()
        .text_size(FIELD_TEXT)
}

/// The face without a corner. The edge is there all the time, so the text stays in place when
/// focus or an error colors it.
fn field_look<T: Styled>(control: T, rush: &RushTheme) -> T {
    control
        .bg(rush.field_face())
        .border_1()
        .border_color(gpui::transparent_black())
}

/// A field for text of any length that sits among [`field_control`]s: it grows with its lines,
/// and looks like them while it holds one.
pub fn growing_field(control: Textarea, rush: &RushTheme) -> Textarea {
    field_look(control.small().py(px(1.0)).px(AREA_INSET), rush)
        .rounded(RADIUS_LG)
        .text_size(FIELD_TEXT)
}

/// The input owns the spacing on both sides of its search icon and clear button: a search that
/// heads a list or popover.
pub fn embedded_search(editor: &Entity<InputState>, rush: &RushTheme) -> Input {
    field_size(Input::new(editor))
        .appearance(false)
        .cleanable(true)
        .prefix(
            Icon::new(IconName::Search)
                .size(crate::theme::ICON_MD)
                .text_color(rush.icon),
        )
}

/// Says that a button opens a list of choices and shows the one that is on. A button whose menu
/// only acts has no mark, or the crate's own caret.
pub fn choice_mark(rush: &RushTheme) -> Icon {
    Icon::new(gpui_kit_assets::IconName::ChevronsUpDown)
        .size(ICON_SM)
        .text_color(rush.icon)
}

/// A choice that fills in a form, faced like a button as macOS has its pop-up buttons: what is
/// chosen now, then a [`choice_mark`] at the end. Add `.dropdown_menu(..)`.
pub fn select_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    select_button_led(id, None, label, rush)
}

/// A [`select_button`] with something small before its choice, such as a [`swatch`].
pub fn select_button_led(
    id: impl Into<ElementId>,
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    sized(ThemeButton::secondary(id)).child(select_choice(lead, label, rush))
}

fn select_choice(
    lead: Option<AnyElement>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .items_center()
        // A button sets its own text size, a step below that of the fields beside it.
        .text_size(FIELD_TEXT)
        .children(lead)
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .child(choice_mark(rush))
}

/// Any color, chosen from a palette or by its hex value, faced like a [`select_button`] with a
/// [`swatch`]. `featured` come first in the palette. The crate's own field is shorter than the
/// controls beside it, so it lies over this face unseen, and takes the pointer and the keyboard.
pub fn color_select(
    state: &Entity<ColorPickerState>,
    featured: Vec<Hsla>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
    window: &Window,
    cx: &App,
) -> Div {
    let color = state.read(cx).value();
    let marked =
        window.last_input_was_keyboard() && state.read(cx).focus_handle(cx).is_focused(window);
    let field = ColorSelect::new(state)
        .small()
        .featured_colors(featured)
        .accessibility_label(label)
        .opacity(0.);
    div()
        .relative()
        .w_full()
        .child(
            h_flex()
                .h(CONTROL_HEIGHT)
                .px(BUTTON_INSET)
                .rounded(RADIUS_PILL)
                .bg(rush.tonal)
                .text_size(FIELD_TEXT)
                .text_color(rush.text)
                .when(marked, |this| this.focus_ring_style(window, cx))
                .child(select_choice(
                    color.map(|color| swatch(color, rush).into_any_element()),
                    color.map_or("None".into(), |color| color_text(color).to_uppercase()),
                    rush,
                )),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .items_end()
                .child(field.w_full()),
        )
}

/// A color as a file holds it: `#4f46e5`, with two more digits when it lets through what is
/// behind it. The crate's `to_hex` cuts each part down, so many colors come out one step darker.
pub fn color_text(color: Hsla) -> String {
    let text = crate::web_page::css(color);
    text.strip_suffix("ff")
        .filter(|short| short.len() == 7)
        .map_or(text.clone(), str::to_owned)
}

/// A color of the user's work, as large as an icon beside its name. The edge keeps one that is
/// close to the surface in sight.
pub fn swatch(color: Hsla, rush: &RushTheme) -> Div {
    div()
        .size(ICON_MD)
        .flex_shrink_0()
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(rush.hair2)
        .bg(color)
}

/// A button that opens a menu to choose from (a filter, a period): its current choice on the
/// secondary face, then a [`choice_mark`] at the end. A choice that fills in a form is a
/// [`select_button`]. Add `.dropdown_menu(..)`.
pub fn menu_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    secondary_button(id).child(menu_label(label.into(), rush))
}

/// What a button that opens a menu reads: its current choice, then a [`choice_mark`].
pub fn menu_label(choice: impl IntoElement, rush: &RushTheme) -> Div {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .child(div().min_w_0().truncate().child(choice))
        .child(choice_mark(rush))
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

/// Disables a field or select: it keeps its resting face and fades
/// whole to `DISABLED_OPACITY` (the crate would otherwise swap in its own faded colours).
pub fn field_disabled<T: FieldControl>(control: T, disabled: bool, rush: &RushTheme) -> T {
    let control = control.set_disabled(disabled);
    if disabled {
        control
            .bg(rush.field_face())
            .text_color(rush.text)
            .border_color(gpui::transparent_black())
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
        .rounded(RADIUS_SHEET)
}

/// A form textarea shares the single-line text inset and grows to fit its rows.
pub fn field_area(editor: &Entity<TextareaState>, rush: &RushTheme) -> Div {
    area_frame(editor, style_field_area(Textarea::new(editor), rush))
}

/// [`field_area`] whose edge turns `danger` while `invalid` (see [`field_invalid`]).
pub fn field_area_invalid(editor: &Entity<TextareaState>, invalid: bool, rush: &RushTheme) -> Div {
    area_frame(
        editor,
        field_invalid(style_field_area(Textarea::new(editor), rush), invalid, rush),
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

fn style_field_area<T: Styled + Sizable>(control: T, rush: &RushTheme) -> T {
    // The small editor already adds part of the padding.
    let frame = control
        .small()
        .py(px(8.0) - Size::Small.input_py())
        .px(AREA_INSET);
    field_look(frame, rush)
        .rounded(RADIUS_LG)
        .text_size(TYPE_SECONDARY)
}

/// Floating layer (menu, hover card, note): `lg` corners on `surfaceRaised` with `shadowFloat`.
pub fn floating_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    surface
        .rounded(RADIUS_LG)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
}

/// [`floating_surface`] with the wider corner of a sheet that holds controls ([`RADIUS_SHEET`]).
pub fn sheet_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    floating_surface(surface, rush).rounded(RADIUS_SHEET)
}

/// [`floating_surface`] round from end to end, for one row of tools or words.
pub fn capsule_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    floating_surface(surface, rush).rounded(RADIUS_PILL)
}

/// Gives a labelled theme button the one control size: height, corner, text and side inset.
fn sized(button: ThemeButton) -> ThemeButton {
    // `XSmall` sets the size of the icon and the spinner; the label brings its own ([`ThemeButton`]).
    button
        .with_size(Size::XSmall)
        .border_1()
        .h(CONTROL_HEIGHT)
        .px(BUTTON_INSET)
        .rounded(RADIUS_PILL)
        .type_size(BUTTON_TEXT)
}

// Buttons come in one size (`DESIGN_RULES.md` "Controls") and five kinds; the place never picks a
// size. Cancel is a [`cancel_button`].

/// Indigo Primary. At most one primary per view.
pub fn primary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::primary(id))
}

/// Secondary: the neutral `tonal` face, no edge.
pub fn secondary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::secondary(id))
}

/// Ghost (labelled): `textMuted`, `fill` hover, `selection` press. Cancel is always a ghost.
pub fn ghost_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::ghost(id))
}

/// Destructive: solid `dangerFill` with white text, at the weight of a primary, for the action
/// that confirms a removal or anything that loses work.
pub fn destructive_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::danger_solid(id))
}

/// Removal: `danger` text on `dangerSurface`, for a removal offered inside a row.
pub fn removal_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::danger(id))
}

/// The only opacity the UI uses for state: a disabled control's content.
pub const DISABLED_OPACITY: f32 = 0.45;

/// Round ghost icon button (28px, 14px icon), as tall as the buttons and fields beside it. Add `.icon(..)` and, since it has no label, `.tooltip(..)`.
pub fn icon_button(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id)
        .small()
        .size(CONTROL_HEIGHT)
        .rounded(RADIUS_PILL)
}

/// The 20px frameless icon inside a line of text or a dense row: a tree's disclosure chevron, a
/// message's trace link, a chip's dismiss. Never beside labelled buttons.
pub fn icon_button_xs(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id).xsmall().rounded(RADIUS_PILL)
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

/// [`action_icon`] on a sheet of glass ([`RushTheme::on_glass`]): a round face of its own, since
/// the sheet has no bar that would hold the buttons together.
pub fn round_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    let label = label.into();
    ThemeButton::custom_smooth(id, rush.fill, rush.selection, rush.selection, rush.text)
        .size(CONTROL_HEIGHT)
        .rounded(RADIUS_PILL)
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// [`action_icon`] at the 20px size, for the corner of a table, a diagram or data in a message.
pub fn corner_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
) -> ThemeButton {
    let label = label.into();
    icon_button_xs(id)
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
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .type_size(TYPE_BODY)
        .text_color(rush.text_muted)
        .when(selected, |row| {
            row.bg(rush.selection)
                .text_color(rush.text)
                .font_weight(gpui::FontWeight::SEMIBOLD)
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

/// The icon that leads a [`sidebar_row`], in the accent colour as macOS draws its sidebars.
pub fn sidebar_icon(icon: impl Into<Icon>, rush: &RushTheme) -> Icon {
    icon.into()
        .size(ICON_LG)
        .flex_shrink_0()
        .text_color(rush.accent_text)
}

/// Section label above a list: Secondary 13/18, `textSubtle`.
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

/// Space beside the rows of [`grouped_rows`].
pub const GROUP_INSET: Pixels = px(14.0);

/// Rows of settings that belong together, on one quiet sheet with a hairline between them, as
/// System Settings has them. The heading stands above it, a note below.
pub fn grouped_rows(rows: impl IntoIterator<Item = AnyElement>, rush: &RushTheme) -> Div {
    v_flex()
        .w_full()
        .px(GROUP_INSET)
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(rush.hair))
                .child(row)
        }))
}

pub fn detail_heading(label: impl Into<SharedString>, rush: &RushTheme) -> Div {
    section_heading(div())
        .text_color(rush.text)
        .child(label.into())
}

/// Where the part a [`disclosure_row`] opens starts: under the row's label, past its chevron.
pub const DISCLOSURE_INSET: Pixels = px(22.0);

/// The chevron of a [`disclosure_row`]: right while closed, down while open.
pub fn disclosure_icon(open: bool) -> gpui_kit_assets::IconName {
    if open {
        gpui_kit_assets::IconName::ChevronDown
    } else {
        gpui_kit_assets::IconName::ChevronRight
    }
}

/// A part shown on demand (a list, a long text, a form used now and then): a chevron, what the
/// part holds, and on the right its sum in a few words ("1 of 3 failing"). A click opens it
/// under the row at [`DISCLOSURE_INSET`]. The chevron and label line up with the text above;
/// the hover fill reaches 8px past both edges, so put rows in a column that stretches them.
pub fn disclosure_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    summary: impl IntoElement,
    open: bool,
    rush: &RushTheme,
) -> SmoothDiv {
    h_flex()
        .id(id)
        .h(CONTROL_HEIGHT)
        .ml(px(-8.0))
        .mr(px(-8.0))
        .px(px(8.0))
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .child(
            Icon::new(disclosure_icon(open))
                .size(ICON_MD)
                .flex_shrink_0()
                .text_color(rush.icon),
        )
        .child(
            // A label takes what it needs before the sum does, and ends in an ellipsis past that.
            div()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(label.into()),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .justify_end()
                .gap_1p5()
                .items_center()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(summary),
        )
        .smooth()
        .transition_bg()
        .hover_bg(rush.fill)
        .active_bg(rush.selection)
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

/// A list row that opens beside its list: `selection` behind the open one, `fill` under the
/// pointer. The fill alone says which one is open, so rows carry no marker of their own.
pub fn pick_row(row: gpui::Stateful<Div>, selected: bool, rush: &RushTheme) -> SmoothDiv {
    let hover = rush.fill;
    row.rounded(RADIUS_MD)
        .cursor_pointer()
        .bg(if selected {
            rush.selection
        } else {
            gpui::transparent_black()
        })
        .smooth()
        .transition_bg()
        .when(!selected, |row| row.hover_bg(hover))
        .active_bg(rush.selection)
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
        .child(div().flex_shrink_0().child(label.into()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rush.text_muted)
                .child(value),
        )
}

/// Independent secondary facts or metrics separated by horizontal spacing instead of inline
/// separator punctuation. Empty or whitespace-only entries are dropped so callers never show an
/// orphaned gap or placeholder.
pub fn meta_row(
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    rush: &RushTheme,
) -> Option<Div> {
    let entries: Vec<SharedString> = items
        .into_iter()
        .map(Into::into)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if entries.is_empty() {
        return None;
    }
    Some(
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .children(entries.into_iter().map(|item| div().child(item))),
    )
}

/// Segmented control: a `tonal` track as tall as the controls beside it (`CONTROL_HEIGHT`) with
/// 2px padding; the chosen segment sits on a `segment_selected` thumb with a `hair` ring and
/// `shadowControl`, which slides to the next choice. One tab stop; arrows, Home and End choose
/// a segment.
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
        toolbar: false,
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

/// What a segmented control keeps between frames: its focus, and where each segment sits in the
/// track (left edge and width), so the thumb can slide from one to the next.
struct SegmentTrack {
    focus: gpui::FocusHandle,
    spans: Vec<(f32, f32)>,
}

/// Where each segment sits from its track's left edge, `inset` before the first, from the bounds
/// of the segments alone.
fn segment_spans(segments: &[gpui::Bounds<Pixels>], inset: Pixels) -> Vec<(f32, f32)> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };
    segments
        .iter()
        .map(|segment| {
            let left = segment.origin.x - first.origin.x + inset;
            (f32::from(left), f32::from(segment.size.width))
        })
        .collect()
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
    toolbar: bool,
    on_select: SegmentHandler<T>,
}

impl<T: Copy + PartialEq + 'static> SegmentedControl<T> {
    /// Dimmed, not focusable, and clicks and keys do nothing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Stands in a header row: the track is the row's capsule ([`toolbar_face`]), and the chosen
    /// segment a tint on it.
    pub fn toolbar(mut self) -> Self {
        self.toolbar = true;
        self
    }

    /// Spans the full width, splitting it evenly between the segments.
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }
}

impl<T: Copy + PartialEq + 'static> gpui::RenderOnce for SegmentedControl<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_component::ThemeStyled as _;

        let rush = self.rush;
        let disabled = self.disabled;
        let fill = self.fill;
        let toolbar = self.toolbar;
        // On a capsule the segments are as tall as the buttons beside them, on one of the same.
        let (inset, segment) = if toolbar {
            (toolbar_padding(&rush), CONTROL_HEIGHT)
        } else {
            (SEGMENT_INSET, CONTROL_HEIGHT - SEGMENT_INSET * 2.0)
        };
        let chosen = move |face: Div| {
            let face = face.h(segment).rounded(RADIUS_PILL).border_1();
            if toolbar {
                face.bg(if rush.native_toolbar {
                    rush.on_glass().selection
                } else {
                    rush.selection
                })
                .border_color(gpui::transparent_black())
            } else {
                face.bg(rush.segment_selected)
                    .border_color(rush.hair)
                    .shadow(rush.shadow_control())
            }
        };
        let state = window.use_keyed_state(ElementId::from(self.id_prefix.clone()), cx, |_, cx| {
            SegmentTrack {
                focus: cx.focus_handle(),
                spans: Vec::new(),
            }
        });
        let focus = state.read(cx).focus.clone();
        // Keep arrow keys active after a click, but only show the ring for keyboard input.
        let focus_visible =
            !disabled && window.last_input_was_keyboard() && focus.is_focused(window);
        let values: Vec<T> = self.options.iter().map(|(v, _)| *v).collect();
        let current = values.iter().position(|v| *v == self.selected);

        // Once the segments have been measured the choice is one thumb behind them; until then
        // (and in still captures) the chosen segment wears the same face itself.
        let span = (state.read(cx).spans.len() == values.len())
            .then(|| current.map(|index| state.read(cx).spans[index]))
            .flatten()
            .filter(|_| motion_allowed(cx));
        let thumb = span.map(|(left, width)| {
            let left = slide_value((self.id_prefix.clone(), "thumb-left"), left, window, cx);
            let width = slide_value((self.id_prefix.clone(), "thumb-width"), width, window, cx);
            chosen(div())
                .absolute()
                .top(inset)
                .left(px(left))
                .w(px(width))
        });
        let has_thumb = thumb.is_some();
        let count = values.len();

        let mut track = h_flex()
            .relative()
            .on_children_prepainted(move |bounds, window, cx| {
                // The glass probe and moving thumb precede the actual options.
                let segments = &bounds[bounds.len().saturating_sub(count)..];
                let spans = segment_spans(segments, inset);
                let moved = state.update(cx, |track, _| {
                    let moved = track.spans != spans;
                    track.spans = spans;
                    moved
                });
                if moved {
                    let state = state.clone();
                    window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
                }
            })
            .children(thumb)
            .id((self.id_prefix.clone(), usize::MAX))
            .items_center()
            .p(inset)
            .gap(SEGMENT_INSET)
            .map(|track| {
                if toolbar {
                    toolbar_face(track, &rush)
                } else {
                    track.h(CONTROL_HEIGHT).rounded(RADIUS_PILL).bg(rush.tonal)
                }
            })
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
            let wears_face = is_selected && !has_thumb;
            let handler = self.on_select.clone();
            let focus = focus.clone();
            let seg_id = (self.id_prefix.clone(), idx);
            let face = if wears_face {
                chosen(h_flex())
            } else {
                h_flex()
                    .h(segment)
                    .rounded(RADIUS_PILL)
                    .border_1()
                    .border_color(gpui::transparent_black())
            };
            let seg = face
                .id(seg_id.clone())
                .items_center()
                .justify_center()
                .px(BUTTON_INSET - SEGMENT_INSET)
                .when(fill, |this| this.flex_1())
                .type_size(BUTTON_TEXT)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if is_selected {
                    rush.text
                } else {
                    rush.text_muted
                })
                .smooth()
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
