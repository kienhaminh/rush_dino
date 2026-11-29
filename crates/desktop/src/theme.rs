use gpui::{App, Global, Hsla, Pixels, Window, WindowAppearance, px, rgb};
use gpui_component::{Theme as ComponentTheme, ThemeColor, ThemeMode};
use serde::{Deserialize, Serialize};

use crate::fonts::{MONO_FONT_FAMILY, UI_FONT_FAMILY};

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

/// Corner radii (`docs/design.md` §5.1, `Theme.swift` `Radius`).
pub const RADIUS_XS: Pixels = px(4.0);
pub const RADIUS_CONTROL_SM: Pixels = px(5.0);
pub const RADIUS_SM: Pixels = px(6.0);
pub const RADIUS_TRACK: Pixels = px(7.0);
pub const RADIUS_MD: Pixels = px(10.0);
pub const RADIUS_LG: Pixels = px(14.0);
pub const RADIUS_PILL: Pixels = px(999.0);

/// Type scale in points/pixels (`docs/design.md` §4, `Theme.swift`).
pub const TYPE_DISPLAY: Pixels = px(32.0);
pub const TYPE_HEADING: Pixels = px(24.0);
pub const TYPE_TITLE: Pixels = px(20.0);
pub const TYPE_HEADLINE: Pixels = px(15.0);
pub const TYPE_BODY: Pixels = px(14.0);
pub const TYPE_SECONDARY: Pixels = px(13.0);
pub const TYPE_MICRO: Pixels = px(12.0);
pub const TYPE_EYEBROW: Pixels = px(11.0);

/// Readable column width for chat transcript and composer (`docs/design.md` §5.1).
pub const COLUMN_MAX_WIDTH: Pixels = px(768.0);
/// Maximum width of a chat bubble (`80%` of `COLUMN_MAX_WIDTH`).
pub const BUBBLE_MAX_WIDTH: Pixels = px(768.0 * 0.8);

/// 8-color chart palette (`docs/design.md` §2.1, `Theme.swift` `Series`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Series {
    pub indigo: Hsla,
    pub teal: Hsla,
    pub sky: Hsla,
    pub purple: Hsla,
    pub green: Hsla,
    pub amber: Hsla,
    pub pink: Hsla,
    pub grey: Hsla,
}

impl Series {
    pub const fn dark_hex() -> [u32; 8] {
        [
            0x8FAAD0, 0x50627A, 0x4D9BFF, 0xA582FF, 0x00BA69, 0xE28600, 0xFF6463, 0x8D8D8D,
        ]
    }

    pub const fn light_hex() -> [u32; 8] {
        [
            0x4C6D96, 0x93A7BF, 0x0B6DD3, 0x7547D0, 0x00854A, 0xAA6300, 0xCD2834, 0x7E7E7E,
        ]
    }

    pub fn dark() -> Self {
        let [s1, s2, s3, s4, s5, s6, s7, s8] = Self::dark_hex().map(hex);
        Self {
            indigo: s1,
            teal: s2,
            sky: s3,
            purple: s4,
            green: s5,
            amber: s6,
            pink: s7,
            grey: s8,
        }
    }

    pub fn light() -> Self {
        let [s1, s2, s3, s4, s5, s6, s7, s8] = Self::light_hex().map(hex);
        Self {
            indigo: s1,
            teal: s2,
            sky: s3,
            purple: s4,
            green: s5,
            amber: s6,
            pink: s7,
            grey: s8,
        }
    }

    pub fn all(&self) -> [Hsla; 8] {
        [
            self.indigo,
            self.teal,
            self.sky,
            self.purple,
            self.green,
            self.amber,
            self.pink,
            self.grey,
        ]
    }

    pub fn at(&self, index: usize) -> Hsla {
        let all = self.all();
        all[index % all.len()]
    }
}

/// RushDino semantic palette (`docs/design.md` §2, `macos/Sources/RushDinoMac/Theme.swift`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RushTheme {
    pub preference: AppearancePreference,
    pub is_dark: bool,

    pub chrome: Hsla,
    pub canvas: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub sunken: Hsla,
    pub item: Hsla,
    pub item_raised: Hsla,
    pub fill: Hsla,
    pub selection: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,

    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_subtle: Hsla,
    pub icon: Hsla,

    pub hair: Hsla,
    pub hair2: Hsla,
    pub hair3: Hsla,
    pub hover: Hsla,
    pub press: Hsla,

    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_hover: Hsla,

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
pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

impl RushTheme {
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn dark() -> Self {
        let text = hex(0xF5F5F5);
        let attention = hex(0xE28600);
        let success = hex(0x00BA69);
        Self {
            preference: AppearancePreference::Dark,
            is_dark: true,

            chrome: hex(0x0E0E0E),
            canvas: hex(0x141414),
            surface: hex(0x1F1F1F),
            raised: hex(0x232323),
            sunken: hex(0x0E0E0E),
            item: hex(0x1F1F1F),
            item_raised: hex(0x292929),
            fill: hex(0x2A2A2A),
            selection: hex(0x2C2C2C),
            border: hex(0x292929),
            border_strong: hex(0x444444),

            text,
            text_muted: hex(0xA8A8A8),
            text_subtle: hex(0x969696),
            icon: hex(0x8D8D8D),

            hair: text.alpha(0.09),
            hair2: text.alpha(0.15),
            hair3: text.alpha(0.26),
            hover: text.alpha(0.05),
            press: text.alpha(0.09),

            primary: hex(0xF5F5F5),
            on_primary: hex(0x121212),
            primary_hover: hex(0xDBDBDB),

            accent: hex(0x116DD2),
            on_accent: hex(0xFFFFFF),
            accent_hover: hex(0x1784FB),
            accent_text: hex(0x4D9BFF),
            accent_surface: hex(0x122131),

            user_bubble: hex(0x1C3046),
            on_user_bubble: hex(0xFFFFFF),

            attention,
            on_attention: hex(0x121212),
            attention_surface: hex(0x37270F),
            attention_fill: attention,

            success,
            success_fill: success,
            success_surface: hex(0x0F3022),

            danger: hex(0xFF6463),
            danger_surface: hex(0x3D2121),

            syntax_keyword: hex(0xA582FF),
            syntax_string: success,
            syntax_number: attention,

            series: Series::dark(),
        }
    }

    pub fn light() -> Self {
        let text = hex(0x1C1C1C);
        let attention = hex(0xAA6300);
        let success = hex(0x00854A);
        Self {
            preference: AppearancePreference::Light,
            is_dark: false,

            chrome: hex(0xF5F5F5),
            canvas: hex(0xFFFFFF),
            surface: hex(0xFFFFFF),
            raised: hex(0xFFFFFF),
            sunken: hex(0xF3F3F3),
            item: hex(0xF3F3F3),
            item_raised: hex(0xFFFFFF),
            fill: hex(0xECECEC),
            selection: hex(0xE9E9E9),
            border: hex(0xE1E1E1),
            border_strong: hex(0xC6C6C6),

            text,
            text_muted: hex(0x626262),
            text_subtle: hex(0x6E6E6E),
            icon: hex(0x7E7E7E),

            hair: text.alpha(0.09),
            hair2: text.alpha(0.15),
            hair3: text.alpha(0.26),
            hover: text.alpha(0.05),
            press: text.alpha(0.09),

            primary: hex(0x1C1C1C),
            on_primary: hex(0xFCFCFC),
            primary_hover: hex(0x363636),

            accent: hex(0x126FD4),
            on_accent: hex(0xFFFFFF),
            accent_hover: hex(0x0E5CB5),
            accent_text: hex(0x0B6DD3),
            accent_surface: hex(0xE5F0FB),

            user_bubble: hex(0x126FD4),
            on_user_bubble: hex(0xFFFFFF),

            attention,
            on_attention: hex(0xFFFFFF),
            attention_surface: hex(0xF2EADE),
            attention_fill: attention,

            success,
            success_fill: success,
            success_surface: hex(0xDEEEE7),

            danger: hex(0xCD2834),
            danger_surface: hex(0xF6E3E4),

            syntax_keyword: hex(0x7547D0),
            syntax_string: success,
            syntax_number: attention,

            series: Series::light(),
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
    /// (MenuItem, ListItem, Ghost buttons), whereas RushDino's blue signal maps to
    /// `ring`, `info`, `progress_bar`, and `link`.
    pub fn apply_to_component_colors(&self, c: &mut ThemeColor) {
        c.background = self.canvas;
        c.foreground = self.text;
        c.muted = self.fill;
        c.muted_foreground = self.text_muted;
        c.border = self.border;
        c.input = self.border_strong;
        c.ring = self.accent;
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

        // Primary inverse action.
        c.primary = self.primary;
        c.primary_foreground = self.on_primary;
        c.primary_hover = self.primary_hover;
        c.primary_active = self.primary_hover;

        // Secondary tonal surface.
        c.secondary = self.fill;
        c.secondary_foreground = self.text;
        c.secondary_hover = self.selection;
        c.secondary_active = self.selection;

        // Default button = RushDino secondary button (`surface` face, `hair2`/`border_strong` ring).
        c.button = self.surface;
        c.button_foreground = self.text;
        c.button_hover = self.fill;
        c.button_active = self.selection;

        c.button_primary = self.primary;
        c.button_primary_foreground = self.on_primary;
        c.button_primary_hover = self.primary_hover;
        c.button_primary_active = self.primary_hover;

        c.button_secondary = self.fill;
        c.button_secondary_foreground = self.text;
        c.button_secondary_hover = self.selection;
        c.button_secondary_active = self.selection;

        // Semantic statuses & tinted buttons.
        c.info = self.accent;
        c.info_foreground = self.on_accent;
        c.info_hover = self.accent_hover;
        c.info_active = self.accent_hover;
        c.button_info = self.accent_surface;
        c.button_info_foreground = self.accent_text;
        c.button_info_hover = self.accent_surface.blend(self.accent.alpha(0.14));
        c.button_info_active = self.accent_surface.blend(self.accent.alpha(0.22));

        c.warning = self.attention;
        c.warning_foreground = self.on_attention;
        c.warning_hover = self.attention;
        c.warning_active = self.attention;
        c.button_warning = self.attention_surface;
        c.button_warning_foreground = self.attention;
        c.button_warning_hover = self.attention_surface.blend(self.attention.alpha(0.14));
        c.button_warning_active = self.attention_surface.blend(self.attention.alpha(0.22));

        c.success = self.success;
        c.success_foreground = self.on_accent;
        c.success_hover = self.success;
        c.success_active = self.success;
        c.button_success = self.success_surface;
        c.button_success_foreground = self.success;
        c.button_success_hover = self.success_surface.blend(self.success.alpha(0.14));
        c.button_success_active = self.success_surface.blend(self.success.alpha(0.22));

        c.danger = self.danger;
        c.danger_foreground = self.on_accent;
        c.danger_hover = self.danger;
        c.danger_active = self.danger;
        c.button_danger = self.danger_surface;
        c.button_danger_foreground = self.danger;
        c.button_danger_hover = self.danger_surface.blend(self.danger.alpha(0.16));
        c.button_danger_active = self.danger_surface.blend(self.danger.alpha(0.26));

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

        c.chart_1 = self.series.indigo;
        c.chart_2 = self.series.teal;
        c.chart_3 = self.series.sky;
        c.chart_4 = self.series.purple;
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
        c.magenta = self.series.purple;
        c.magenta_light = self.series.purple.alpha(0.2);
        c.cyan = self.series.teal;
        c.cyan_light = self.series.teal.alpha(0.2);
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

    let rush = RushTheme::for_mode(is_dark, preference);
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
        theme.font_family = UI_FONT_FAMILY.into();
        theme.mono_font_family = MONO_FONT_FAMILY.into();
        // `gpui_component::Root` sets `window.set_rem_size(theme.font_size)`; keep the standard
        // 16px rem scale so all `rem`-based icons, buttons, and spacing render at natural size.
        theme.font_size = px(16.0);
        theme.mono_font_size = TYPE_SECONDARY;
        theme.radius = RADIUS_SM;
        theme.radius_lg = RADIUS_LG;
        theme.window_radius = px(16.0);
        theme.shadow = false;
    });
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
