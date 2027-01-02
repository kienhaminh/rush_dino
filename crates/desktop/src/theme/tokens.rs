use std::time::Duration;

use gpui::{Hsla, Pixels, Styled, px, rgb};
use serde::{Deserialize, Serialize};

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

/// Corner radii: six for components, then one that is not a component's
/// corner. A container that wraps a rounded child with a gap uses the child's corner plus the
/// gap (the segmented track), so nested corners stay concentric.
/// Chips, swatches, check marks.
pub const RADIUS_SM: Pixels = px(6.0);
/// Everything of [`CONTROL_HEIGHT`] (buttons, icon buttons, fields, segmented controls), and the
/// rows, menu items and small cards beside them.
pub const RADIUS_MD: Pixels = px(8.0);
/// Half of a one-row box to write in ([`capsule_field`]), which keeps it as the text grows.
pub const RADIUS_CAPSULE: Pixels = px(18.0);
/// Lists, panels, menus, hover cards and notes that pass.
pub const RADIUS_LG: Pixels = px(12.0);
/// A sheet of its own over the page: a popover, a dialog, the chat box, the "Needs you" list. Its
/// corner turns in step with the rows, fields and buttons set into it.
pub const RADIUS_SHEET: Pixels = px(14.0);
/// What is round from end to end: tags, dots, switches, portraits and the send button.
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
/// Only frameless inline icons ([`icon_button_xs`]) are smaller.
pub const CONTROL_HEIGHT: Pixels = px(28.0);
/// Side inset of a labelled button.
pub(super) const BUTTON_INSET: Pixels = px(12.0);
/// Label size of buttons and segments, the one macOS gives its own controls.
pub(super) const BUTTON_TEXT: Pixels = TYPE_SECONDARY;
/// Text size inside fields and selects: what people type and read back stays 13px.
pub(super) const FIELD_TEXT: Pixels = TYPE_SECONDARY;

/// The gap between a segmented track and the chips inside it.
pub(super) const SEGMENT_INSET: Pixels = px(2.0);
pub(super) const FIELD_INSET: Pixels = px(10.0);
/// What a small editor of several lines leaves of [`FIELD_INSET`].
pub(super) const AREA_INSET: Pixels = px(2.0);

/// The window's rem: `gpui_component::Root` sets it from `theme.font_size`.
pub(super) const ROOT_REM: Pixels = px(16.0);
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
        self.font_features(crate::platform::fonts::ui_tabular_features())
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

#[inline]
#[allow(clippy::disallowed_methods)] // Canonical token constructor inside theme.rs.
pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}
