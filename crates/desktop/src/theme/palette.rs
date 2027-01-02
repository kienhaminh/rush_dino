use std::sync::Arc;

use gpui::{App, BoxShadow, Global, Hsla, Window, WindowAppearance, px};
use gpui_component::{Theme as ComponentTheme, ThemeColor, ThemeMode};

use crate::platform::fonts::{MONO_FONT_FAMILY, UI_FONT_FAMILY};

use super::accent;
use super::motion_tokens;
use super::tokens::{
    AppearancePreference, RADIUS_LG, RADIUS_SM, ROOT_REM, Series, TYPE_SECONDARY, hex,
};

/// RushDino semantic palette; this file is the only source of design tokens.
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

    /// The same theme for what is drawn on a sheet of the system's glass (`crate::platform::glass`: a popover,
    /// the menu bar's panel), where nothing opaque may cover the sheet: faces are tints of the
    /// text, a field is a lighter pane, and quieter text is the text let through, so it follows
    /// what shines from behind instead of sinking into it.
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
            [0.24, 0.22, 0.28]
        } else {
            [0.04, 0.05, 0.08]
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

    /// What floats just over the content it belongs to (the chat box): the same light as [`Self::shadow_float`], closer to the page and without its
    /// ring, since these draw their own edge.
    #[allow(clippy::disallowed_methods)] // Canonical elevation token in theme.rs.
    pub fn shadow_lift(&self) -> Vec<BoxShadow> {
        let ink = self.shadow_ink();
        let [contact, soft] = if self.is_dark {
            [0.20, 0.20]
        } else {
            [0.03, 0.04]
        };
        vec![
            BoxShadow::new(px(0.0), px(1.0), ink.opacity(contact)).blur_radius(px(2.0)),
            BoxShadow::new(px(0.0), px(6.0), ink.opacity(soft))
                .blur_radius(px(20.0))
                .spread_radius(px(-6.0)),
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
