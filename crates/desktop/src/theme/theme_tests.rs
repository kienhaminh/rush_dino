use gpui::{Hsla, Pixels, Styled, px};
use gpui_base::motion::Interpolate as _;

use super::{CONTROL_HEIGHT, accent, icon_button};
use super::{
    DIALOG_TRAVEL, DISABLED_OPACITY, FieldControl, ICON_LG, ICON_MD, ICON_SM, ICON_TILE,
    MOTION_FAST, RADIUS_LG, RADIUS_MARK, RADIUS_MD, RADIUS_PILL, RADIUS_SHEET, RADIUS_SM,
    ROW_NAME_INSET, RushTheme, SmoothColor, TAG_HEIGHT, TYPE_BODY, TYPE_EYEBROW, TYPE_HEADING,
    TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, TypeScale as _, capsule_surface,
    dialog_entrance, dialog_surface, field_control, field_disabled, field_invalid, field_look,
    floating_surface, ghost_button, line_height, motion_tokens, primary_button, prose_line_height,
    secondary_button, select_button, sheet_surface, style_field_area,
};
use super::{
    DIALOG_WIDTH_LG, DIALOG_WIDTH_MD, DIALOG_WIDTH_SM, DialogWidth, DotTone, TRY_AGAIN,
    plain_reason,
};

fn hsla_to_srgb(color: Hsla) -> (f64, f64, f64) {
    let rgba = gpui::Rgba::from(color);
    (f64::from(rgba.r), f64::from(rgba.g), f64::from(rgba.b))
}

fn linearize_channel(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Hsla) -> f64 {
    let (r, g, b) = hsla_to_srgb(color);
    0.2126 * linearize_channel(r) + 0.7152 * linearize_channel(g) + 0.0722 * linearize_channel(b)
}

fn contrast_ratio(fg: Hsla, bg: Hsla) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn sidebar_destinations_stay_legible_and_unruled_in_both_themes() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        for selected in [false, true] {
            let mut row = super::sidebar_row("destination", selected, &rush);
            let style = row.style();
            assert!(style.border_widths.top.is_none() && style.border_widths.bottom.is_none());
            let face = if selected {
                rush.selection
            } else {
                rush.chrome
            };
            assert_eq!(
                style.background.as_ref().and_then(|bg| bg.color()),
                selected.then_some(rush.selection.into())
            );
            let label = style.text.color.expect("explicit sidebar text color");
            assert!(contrast_ratio(label, face) >= 4.5);
        }
    }
}

#[test]
fn avatar_accents_keep_their_foreground_and_fill_visible_in_both_themes() {
    for theme in [RushTheme::light(), RushTheme::dark()] {
        for color in super::BOT_AVATAR_COLORS {
            let paint = color.paint(theme.is_dark);
            assert_eq!(
                paint.on_fill,
                if theme.is_dark { 0x000000 } else { 0xFFFFFF }
            );
            let foreground = contrast_ratio(super::hex(paint.on_fill), super::hex(paint.fill));
            assert!(
                foreground >= 4.5,
                "{} accent contrast {foreground:.2}",
                color.id
            );
            let body = super::hex(paint.fill);
            for surface in [
                theme.chrome,
                theme.selection,
                theme.fill,
                theme.canvas,
                theme.raised,
            ] {
                let ratio = contrast_ratio(body, surface);
                assert!(ratio >= 3.0, "{} silhouette contrast {ratio:.2}", color.id);
            }
        }
    }
}

#[test]
fn dark_theme_meets_wcag_contrast_targets() {
    let t = RushTheme::dark();
    assert_theme_contrast(&t, t.surface, 5.6);
}

#[test]
fn light_theme_meets_wcag_contrast_floors() {
    let t = RushTheme::light();
    assert_theme_contrast(&t, t.item, 4.2);
}

fn assert_theme_contrast(t: &RushTheme, worst: Hsla, color_floor: f64) {
    assert!(contrast_ratio(t.text, worst) >= 15.0);
    assert!(contrast_ratio(t.on_primary, t.primary) >= 4.9);
    assert!(contrast_ratio(t.on_primary, t.primary_hover) >= 4.5);
    assert!(contrast_ratio(t.text_muted, worst) >= 5.6);
    assert!(contrast_ratio(t.text_subtle, t.fill) >= 4.5);
    assert!(contrast_ratio(t.on_accent, t.accent) >= 4.9);
    for (name, color) in [
        ("accent_text", t.accent_text),
        ("attention", t.attention),
        ("success", t.success),
        ("danger", t.danger),
        ("syntax_keyword", t.syntax_keyword),
    ] {
        let ratio = contrast_ratio(color, worst);
        assert!(
            ratio >= color_floor,
            "{name} contrast {ratio:.2} < {color_floor}"
        );
    }
    // Primary actions wear the indigo accent (DESIGN_RULES.md).
    assert_eq!(t.primary, t.accent);
}

#[test]
fn radius_and_typography_scales_are_strictly_ordered() {
    // One control corner and three container corners, nothing between them.
    let radii = [RADIUS_SM, RADIUS_MD, RADIUS_LG, RADIUS_SHEET, RADIUS_PILL];
    assert_eq!(radii[..4], [px(6.0), px(10.0), px(14.0), px(20.0)]);
    for pair in radii.windows(2) {
        assert!(pair[0] < pair[1], "radius order violated: {pair:?}");
    }

    let type_sizes = [
        TYPE_EYEBROW,
        TYPE_MICRO,
        TYPE_SECONDARY,
        TYPE_BODY,
        TYPE_HEADLINE,
        TYPE_TITLE,
        TYPE_HEADING,
    ];
    for pair in type_sizes.windows(2) {
        assert!(pair[0] < pair[1], "type scale order violated: {pair:?}");
    }
}

#[test]
fn every_text_size_has_one_ui_line_and_one_paragraph_line() {
    let ui = [
        (TYPE_EYEBROW, 14.0),
        (TYPE_MICRO, 16.0),
        (TYPE_SECONDARY, 18.0),
        (TYPE_BODY, 20.0),
        (TYPE_HEADLINE, 20.0),
        (TYPE_TITLE, 26.0),
        (TYPE_HEADING, 32.0),
    ];
    for (size, line) in ui {
        assert_eq!(line_height(size), px(line), "UI line for {size:?}");
        assert!(line_height(size) > size, "a line is taller than its text");
    }
    // Paragraphs read at one and a half lines, like the chat transcript.
    let prose = [
        (TYPE_MICRO, 18.0),
        (TYPE_SECONDARY, 20.0),
        (TYPE_BODY, 21.0),
        (TYPE_HEADLINE, 23.0),
    ];
    for (size, line) in prose {
        assert_eq!(
            prose_line_height(size),
            px(line),
            "paragraph line for {size:?}"
        );
        assert!(prose_line_height(size) >= line_height(size));
    }

    let mut probe = gpui::div().type_size(TYPE_SECONDARY);
    let style = probe.style().clone();
    assert_eq!(style.text.font_size, Some(TYPE_SECONDARY.into()));
    assert_eq!(style.text.line_height, Some(px(18.0).into()));
}

#[test]
fn icons_come_in_three_sizes_with_a_tile_glyph_apart() {
    assert_eq!([ICON_SM, ICON_MD, ICON_LG], [px(12.0), px(14.0), px(16.0)]);
    // The glyph that stands in for a logo is sized with pictures, above every icon.
    assert!(ICON_TILE > ICON_LG);
    // A row's icon is no taller than the secondary line beside it.
    assert!(ICON_MD <= line_height(TYPE_SECONDARY));
    // Thin marks round less than any control.
    assert!(RADIUS_MARK < RADIUS_SM);
}

#[test]
fn a_choice_grid_keeps_its_columns_on_a_short_last_row() {
    use super::choice_grid_rows;
    let full = choice_grid_rows(16, 4);
    assert_eq!(full.len(), 4);
    assert!(
        full.iter()
            .all(|row| row.len() == 4 && row.iter().all(Option::is_some))
    );
    assert_eq!(
        choice_grid_rows(10, 4),
        vec![
            vec![Some(0), Some(1), Some(2), Some(3)],
            vec![Some(4), Some(5), Some(6), Some(7)],
            vec![Some(8), Some(9), None, None],
        ]
    );
    assert!(choice_grid_rows(0, 8).is_empty());
}

#[test]
fn a_tag_holds_its_line_with_a_pixel_to_spare() {
    assert_eq!(TAG_HEIGHT - line_height(TYPE_MICRO), px(2.0));
}

#[derive(Default)]
struct ProbeField {
    style: gpui::StyleRefinement,
    size: Option<gpui_component::Size>,
    disabled: bool,
}

impl FieldControl for ProbeField {
    fn set_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for ProbeField {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

impl gpui_component::Sizable for ProbeField {
    fn with_size(mut self, size: impl Into<gpui_component::Size>) -> Self {
        self.size = Some(size.into());
        self
    }
}

fn px_of(length: Option<gpui::AbsoluteLength>) -> Option<Pixels> {
    match length {
        Some(gpui::AbsoluteLength::Pixels(px)) => Some(px),
        _ => None,
    }
}

fn height_of(style: &gpui::StyleRefinement) -> Option<Pixels> {
    match style.size.height {
        Some(gpui::Length::Definite(gpui::DefiniteLength::Absolute(
            gpui::AbsoluteLength::Pixels(px),
        ))) => Some(px),
        _ => None,
    }
}

#[test]
fn a_field_is_as_tall_and_as_round_as_the_buttons_beside_it() {
    let mut field = field_control(ProbeField::default(), &RushTheme::light());
    assert_eq!(field.size, Some(gpui_component::Size::Small));
    let style = field.style();
    assert_eq!(height_of(style), Some(px(28.0)));
    assert_eq!(style.padding.left, Some(px(10.0).into()));
    assert_eq!(style.padding.right, style.padding.left);
    assert_eq!(style.gap.width, Some(gpui::rems(0.375).into()));
    assert_eq!(px_of(style.corner_radii.top_left), Some(RADIUS_PILL));
    assert_eq!(px_of(style.corner_radii.bottom_right), Some(RADIUS_PILL));
    assert_eq!(px_of(style.text.font_size), Some(TYPE_SECONDARY));

    // The button beside it, in a dialog footer or a toolbar alike, is as tall.
    let mut action = primary_button("probe-save");
    assert_eq!(height_of(action.style()), height_of(field.style()));
}

// Failure cases: a field at rest wears an edge or a face of its own beside the buttons and choices
// of its form, a box of several lines looks unlike one of a single line, or a placeholder sinks
// into the face.
#[test]
fn every_field_wears_the_one_face_and_its_placeholder_reads_on_it() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut one = field_control(ProbeField::default(), &rush);
        let mut lines = field_look(ProbeField::default(), &rush);
        for style in [one.style(), lines.style()] {
            assert_eq!(
                style.background.as_ref().and_then(|fill| fill.color()),
                Some(rush.tonal.into())
            );
            assert_eq!(style.border_color, Some(gpui::transparent_black()));
        }
        let mut colors = gpui_component::ThemeColor::default();
        rush.apply_to_component_colors(&mut colors);
        for ground in [rush.canvas, rush.raised, rush.item] {
            let face = over(rush.field_face(), ground);
            let ratio = contrast_ratio(over(colors.muted_foreground, face), face);
            assert!(ratio >= 4.5, "dark={} {ratio:.2}", rush.is_dark);
        }
    }
}

#[test]
fn disabled_field_keeps_its_resting_face_and_fades_whole() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut field = field_disabled(ProbeField::default(), true, &rush);
        assert!(field.disabled);
        let style = field.style();
        assert_eq!(style.opacity, Some(DISABLED_OPACITY));
        assert_eq!(
            style.background.as_ref().and_then(|fill| fill.color()),
            Some(rush.field_face().into())
        );
        assert_eq!(style.text.color, Some(rush.text));
        assert_eq!(style.border_color, Some(gpui::transparent_black()));

        let mut field = field_disabled(ProbeField::default(), false, &rush);
        assert!(!field.disabled);
        let style = field.style();
        assert_eq!(style.opacity, None);
        assert!(style.background.is_none());
    }
}

#[test]
fn dialog_surface_is_raised() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut surface = dialog_surface(gpui::div(), &rush);
        assert_eq!(
            surface
                .style()
                .background
                .as_ref()
                .and_then(|fill| fill.color()),
            Some(rush.raised.into())
        );
    }
}

#[test]
fn multiline_field_aligns_with_single_line_text_and_keeps_its_height() {
    let mut area = style_field_area(ProbeField::default(), &RushTheme::light());
    let size = area.size.expect("textarea size");
    let mut line = field_control(ProbeField::default(), &RushTheme::light());
    let style = area.style();
    assert_eq!(
        Some((size.input_px() + super::AREA_INSET).into()),
        line.style().padding.left
    );
    assert_eq!(style.padding.left, Some(super::AREA_INSET.into()));
    assert_eq!(style.padding.right, style.padding.left);
    assert_eq!(style.padding.top, Some((px(8.0) - size.input_py()).into()));
    assert_eq!(style.padding.bottom, style.padding.top);
    assert_eq!(height_of(style), None);
    assert_eq!(px_of(style.corner_radii.top_left), Some(RADIUS_LG));
    assert_eq!(RADIUS_LG * 2.0, CONTROL_HEIGHT);
    assert_eq!(px_of(style.text.font_size), Some(TYPE_SECONDARY));
}

#[test]
fn floating_surface_is_lg_raised_with_shadow_float() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut surface = floating_surface(gpui::div(), &rush);
        let style = surface.style();
        assert_eq!(px_of(style.corner_radii.top_left), Some(RADIUS_LG));
        assert_eq!(style.box_shadow, Some(rush.shadow_float()));
        assert_eq!(
            style.background.as_ref().and_then(|fill| fill.color()),
            Some(rush.raised.into())
        );
        for (mut shaped, corner) in [
            (sheet_surface(gpui::div(), &rush), RADIUS_SHEET),
            (dialog_surface(gpui::div(), &rush), RADIUS_SHEET),
            (capsule_surface(gpui::div(), &rush), RADIUS_PILL),
        ] {
            assert_eq!(px_of(shaped.style().corner_radii.top_left), Some(corner));
        }
    }
}

#[test]
fn motion_follows_the_design_ladder() {
    let motion = motion_tokens();
    assert_eq!(motion.duration_fast, std::time::Duration::from_millis(150));
    assert_eq!(
        motion.duration_normal,
        std::time::Duration::from_millis(200)
    );
    assert_eq!(motion.duration_slow, std::time::Duration::from_millis(300));
    // Every curve eases out: past halfway at the midpoint, never past the end.
    for easing in [
        &motion.easing_enter,
        &motion.easing_exit,
        &motion.easing_move,
    ] {
        assert!(easing.sample(0.5) > 0.5);
        for step in 0..=20 {
            assert!(easing.sample(step as f32 / 20.0) <= 1.0 + f32::EPSILON);
        }
    }
    // Springs: the whole value equals a bounce-free `Spring::new` at the fast step (no
    // `with_damping` below 1.0); `Spring` exposes no fields, so compare complete values.
    let whole = |spring: gpui_base::Spring| format!("{spring:?}");
    assert_eq!(
        whole(motion.spring_control),
        whole(gpui_base::Spring::new(MOTION_FAST))
    );
    assert_eq!(
        whole(motion.spring_move),
        whole(gpui_base::Spring::new(MOTION_FAST).with_epsilon(0.1))
    );
    assert_eq!(motion.spring_move.epsilon(), 0.1);
    // Dialogs settle a travel the eye catches (the crate's 4px did not), kept short and calm.
    let travel = motion.distance_short.to_pixels(px(16.0));
    assert_eq!(travel, DIALOG_TRAVEL);
    assert!(travel >= px(8.0) && travel <= px(16.0), "{travel:?}");
    assert!(motion.distance_short.0 < motion.distance_medium.0);
    assert_eq!(
        dialog_entrance(),
        gpui_component::dialog::DialogEntrance::FadeSlide
    );
}

#[test]
fn skeletons_breathe_slowly_and_sit_inside_their_line() {
    use super::{SKELETON_PULSE, SKELETON_PULSE_LOW, SKELETON_TEXT_SHARE};
    // A wait reads calm: one breath is far slower than any state change, and never fades out.
    assert!(SKELETON_PULSE >= MOTION_FAST * 8, "{SKELETON_PULSE:?}");
    assert!(SKELETON_PULSE <= std::time::Duration::from_millis(2000));
    assert!((0.4..1.0).contains(&SKELETON_PULSE_LOW));
    // A bar stands for the letters of its line: shorter than the line, so a column of bars
    // keeps the gaps of the text it stands in for.
    for size in [
        TYPE_EYEBROW,
        TYPE_MICRO,
        TYPE_SECONDARY,
        TYPE_BODY,
        TYPE_HEADING,
        TYPE_TITLE,
        TYPE_HEADLINE,
    ] {
        let bar = (f32::from(size) * SKELETON_TEXT_SHARE).round();
        let line = f32::from(line_height(size));
        assert!(
            bar >= f32::from(size) / 2.0 && bar <= line - 6.0,
            "{size:?}: {bar} in {line}"
        );
    }
}

#[test]
fn view_motions_stay_short_and_end_where_they_aim() {
    use super::{
        CURSOR_FADE, CURSOR_GLIDE, DAY_DIVIDER_ENTER, RECEIVED_MESSAGE_ENTER, ROW_ENTER_WINDOW,
        SENT_MESSAGE_ENTER, SIDEBAR_SLIDE, ease_out_cubic, ease_out_quart,
    };
    let short = std::time::Duration::from_millis(300);
    for enter in [
        SENT_MESSAGE_ENTER,
        RECEIVED_MESSAGE_ENTER,
        DAY_DIVIDER_ENTER,
    ] {
        assert!(enter.duration <= short, "{enter:?}");
        // The window that marks a row as entering outlasts its entrance.
        assert!(ROW_ENTER_WINDOW > enter.duration, "{enter:?}");
        assert!(
            enter.fade_share > 0.0 && enter.fade_share <= 1.0,
            "{enter:?}"
        );
    }
    for duration in [CURSOR_GLIDE, CURSOR_FADE, SIDEBAR_SLIDE] {
        assert!(duration <= short, "{duration:?}");
    }
    for curve in [ease_out_cubic, ease_out_quart] {
        assert_eq!(curve(0.0), 0.0);
        assert_eq!(curve(1.0), 1.0);
        assert!(curve(0.5) > 0.5);
    }
}

/// `top` painted over `base` (an opaque colour), as the screen shows it.
fn over(top: Hsla, base: Hsla) -> Hsla {
    let (tr, tg, tb) = hsla_to_srgb(top);
    let (br, bg, bb) = hsla_to_srgb(base);
    let a = f64::from(top.a);
    let mix = |t: f64, b: f64| (t * a + b * (1.0 - a)) as f32;
    gpui::Rgba {
        r: mix(tr, br),
        g: mix(tg, bg),
        b: mix(tb, bb),
        a: 1.0,
    }
    .into()
}

// Failure cases: something opaque covers the glass, or words sink into what shines through it.
#[test]
fn words_on_glass_read_over_what_shines_through_and_nothing_covers_it() {
    // As dark and as bright as the system lets a light and a dark sheet become.
    for (theme, grounds) in [
        (
            RushTheme::light(),
            [super::hex(0xC0C0C4), super::hex(0xFFFFFF)],
        ),
        (
            RushTheme::dark(),
            [super::hex(0x000000), super::hex(0x4A4A50)],
        ),
    ] {
        let rush = theme.on_glass();
        assert_eq!((rush.canvas.a, rush.chrome.a), (0.0, 0.0));
        for face in [rush.surface, rush.item, rush.fill, rush.selection] {
            assert!(face.a > 0.0 && face.a < 1.0);
        }
        assert!(rush.item.a < rush.fill.a && rush.fill.a < rush.selection.a);
        assert_eq!(rush.raised.a, 1.0, "a menu over the sheet hides it");
        for ground in grounds {
            for face in [ground, over(rush.surface, ground), over(rush.fill, ground)] {
                for (name, color, least) in [
                    ("text", rush.text, 4.5),
                    ("text_muted", rush.text_muted, 4.5),
                    ("text_subtle", rush.text_subtle, 4.5),
                    ("icon", rush.icon, 3.0),
                ] {
                    let ratio = contrast_ratio(over(color, face), face);
                    assert!(
                        ratio >= least,
                        "dark={} {name}: {ratio:.2} < {least}",
                        rush.is_dark
                    );
                }
            }
            // A sidebar's icons take the accent, whichever the user picked, on a resting row and
            // on the chosen one.
            let accents = accent::tests::OFFERED.map(|(_, light, dark)| {
                let picked = theme.with_accent(accent::tests::offered(light, dark));
                picked.on_glass().accent_text
            });
            for face in [
                ground,
                over(rush.fill, ground),
                over(rush.selection, ground),
            ] {
                let icons = accents.iter().chain([&rush.accent_text]);
                let icons = icons.map(|color| ("sidebar icon", *color, 3.0));
                for (name, color, least) in icons.chain([("chosen row", rush.text, 4.5)]) {
                    let ratio = contrast_ratio(over(color, face), face);
                    assert!(
                        ratio >= least,
                        "dark={} {name}: {ratio:.2} < {least}",
                        rush.is_dark
                    );
                }
            }
        }
    }
}

#[test]
fn segmented_chosen_segment_sits_above_its_track_on_every_surface() {
    for theme in [RushTheme::light(), RushTheme::dark()] {
        for surface in [
            theme.canvas,
            theme.surface,
            theme.item,
            theme.raised,
            theme.fill,
        ] {
            let track = over(theme.tonal, surface);
            let chip = over(theme.segment_selected, track);
            assert!(
                relative_luminance(chip) > relative_luminance(track) * 1.08,
                "dark={} chip {chip:?} does not lift above track {track:?}",
                theme.is_dark
            );
        }
    }
}

#[test]
fn needs_you_has_its_own_dot_apart_from_running_and_failed() {
    for rush in [RushTheme::dark(), RushTheme::light()] {
        let attention = DotTone::Attention.color(&rush);
        assert_eq!(attention, rush.attention_fill);
        for other in [DotTone::Ok, DotTone::Live, DotTone::Bad] {
            assert_ne!(attention, other.color(&rush), "{other:?}");
        }
        // A 6px dot is a graphic: it needs 3:1 on the surfaces rows sit on.
        for surface in [rush.canvas, rush.item, rush.raised] {
            assert!(contrast_ratio(attention, surface) >= 3.0);
        }
    }
}

#[test]
fn a_failed_request_reads_as_what_happened() {
    assert_eq!(
        plain_reason("error sending request for url (http://127.0.0.1:4100/api/tasks)"),
        "The server didn't respond. Check that it's running."
    );
    assert_eq!(
        plain_reason("Server returned HTTP 502"),
        "The server ran into a problem (HTTP 502)."
    );
    assert_eq!(
        plain_reason("Server returned HTTP 404"),
        "The server doesn't offer this yet (HTTP 404). It may need an update."
    );
    assert_eq!(
        plain_reason("Server returned HTTP 403"),
        "The server refused the request (HTTP 403)."
    );
    assert_eq!(
        plain_reason("operation timed out"),
        "The server took too long to answer."
    );
    // A sentence the server wrote passes through; only its first line shows.
    assert_eq!(
        plain_reason("The bot is paused.\ndetail"),
        "The bot is paused."
    );
    assert_eq!(plain_reason("  "), "Something went wrong.");
    // The kind the server sent it under says nothing to the reader.
    assert_eq!(
        plain_reason("provider error: Connect your ChatGPT or Claude subscription."),
        "Connect your ChatGPT or Claude subscription."
    );
    assert_eq!(
        plain_reason("provider error (rate_limit): Too many requests"),
        "Too many requests"
    );
    assert_eq!(
        plain_reason("not found: No bot named Ada"),
        "No bot named Ada"
    );
    assert_eq!(
        plain_reason("Conflict resolved: none"),
        "Conflict resolved: none"
    );
    assert_eq!(TRY_AGAIN, "Try Again");
}

#[test]
fn dialogs_come_in_three_widths() {
    assert!(DIALOG_WIDTH_SM < DIALOG_WIDTH_MD && DIALOG_WIDTH_MD < DIALOG_WIDTH_LG);
    assert_eq!(DialogWidth::Small.px(), px(360.0));
    assert_eq!(DialogWidth::Medium.px(), px(440.0));
    assert_eq!(DialogWidth::Large.px(), px(560.0));
    assert_eq!(DialogWidth::Viewer(px(900.0)).px(), px(900.0));
}

#[test]
fn an_invalid_field_edge_is_danger_and_reads_on_the_field() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut field = field_invalid(ProbeField::default(), true, &rush);
        assert_eq!(field.style().border_color, Some(rush.danger));
        let mut field = field_invalid(ProbeField::default(), false, &rush);
        assert_eq!(field.style().border_color, None);
        // WCAG 1.4.11: the edge that marks the field needs 3:1 against the face it frames,
        // wherever forms sit (page or dialog).
        for surface in [rush.canvas, rush.raised] {
            let face = over(rush.field_face(), surface);
            let ratio = contrast_ratio(rush.danger, face);
            assert!(ratio >= 3.0, "invalid edge {ratio:.2} on {face:?}");
        }
    }
}

#[test]
fn a_form_select_is_as_tall_as_the_fields_beside_it() {
    let rush = RushTheme::light();
    let mut select = select_button("probe-select", "Every day", &rush);
    let style = select.style();
    assert_eq!(height_of(style), Some(CONTROL_HEIGHT));
    assert_eq!(px_of(style.text.font_size), Some(TYPE_SECONDARY));
}

// Failure case: the crate's color field is 4px shorter than the other fields of a form, and its
// text area 4px taller.
#[cfg(feature = "visual-snapshot")]
#[gpui::test]
fn colors_and_growing_text_are_as_tall_as_the_fields_beside_them(cx: &mut gpui::TestAppContext) {
    use gpui::{AppContext as _, InteractiveElement as _, ParentElement as _};
    use gpui_component::{
        color_picker::ColorPickerState,
        input::{Textarea, TextareaState},
    };
    struct Form(gpui::Entity<ColorPickerState>, gpui::Entity<TextareaState>);
    impl gpui::Render for Form {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let rush = RushTheme::light();
            let select = super::color_select(&self.0, Vec::new(), "Fill", &rush, window, cx);
            let text = super::growing_field(Textarea::new(&self.1), &rush);
            gpui::div()
                .child(select.debug_selector(|| "color".to_owned()))
                .child(gpui::div().child(text).debug_selector(|| "text".to_owned()))
        }
    }
    cx.update(gpui_component::init);
    let (form, cx) = cx.add_window_view(|window, cx| {
        Form(
            cx.new(|cx| ColorPickerState::new(window, cx)),
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8)),
        )
    });
    cx.run_until_parked();
    let text = cx.debug_bounds("text").unwrap();
    assert_eq!(text.size.height, CONTROL_HEIGHT);
    let color = cx.debug_bounds("color").unwrap();
    assert_eq!(color.size.height, CONTROL_HEIGHT);
    // What lies over the face opens the palette.
    cx.simulate_click(color.center(), gpui::Modifiers::default());
    form.read_with(cx, |form, cx| assert!(form.0.read(cx).is_open()));
}

// Failure case: the palette writes #16a34a into the file while the field reads #16A349.
#[test]
fn a_color_reads_as_the_file_holds_it() {
    for text in ["#16a34a", "#4f46e5", "#f9fafb", "#00000080"] {
        let color = gpui::Rgba::try_from(text).unwrap().into();
        assert_eq!(super::color_text(color), text);
    }
}

#[test]
fn a_row_body_starts_where_the_row_name_does() {
    // A leading logo is ICON_TILE wide and list rows keep a 12px gap after it.
    assert_eq!(ROW_NAME_INSET, ICON_TILE + px(12.0));
}

#[test]
fn interactive_states_keep_labels_legible_and_focus_distinct() {
    for t in [RushTheme::light(), RushTheme::dark()] {
        let mut c = gpui_component::ThemeColor::default();
        t.apply_to_component_colors(&mut c);
        assert!(contrast_ratio(c.muted_foreground, t.canvas) >= 4.5);
        assert!(contrast_ratio(c.muted_foreground, t.item) >= 4.5);
        if !t.is_dark {
            assert!(
                contrast_ratio(c.muted_foreground, t.canvas)
                    < contrast_ratio(t.text_muted, t.canvas)
            );
        }
        for background in [t.canvas, t.raised, t.item, t.raised.blend(t.field_face())] {
            assert!(contrast_ratio(c.ring, background) >= 3.0);
        }
        for (label, foreground, rest, hover, press) in [
            (
                "primary",
                c.button_primary_foreground,
                c.button_primary,
                c.button_primary_hover,
                c.button_primary_active,
            ),
            (
                "destructive",
                c.button_danger_foreground,
                c.button_danger,
                c.button_danger_hover,
                c.button_danger_active,
            ),
            (
                "attention",
                c.button_warning_foreground,
                c.button_warning,
                c.button_warning_hover,
                c.button_warning_active,
            ),
            (
                "success",
                c.button_success_foreground,
                c.button_success,
                c.button_success_hover,
                c.button_success_active,
            ),
        ] {
            assert_ne!(rest, hover);
            assert_ne!(hover, press);
            assert_ne!(rest, press);
            for face in [rest, hover, press] {
                let contrast = contrast_ratio(foreground, face);
                assert!(
                    contrast >= 4.5,
                    "{label} label contrast {contrast:.2}, dark = {}",
                    t.is_dark
                );
            }
        }
    }
}

#[test]
fn smooth_color_fades_transparent_without_dark_fringe_and_avoids_hue_sweep() {
    let transparent = SmoothColor(gpui::transparent_black());
    let opaque_white: Hsla = gpui::white();
    let mid: gpui::Rgba = transparent
        .interpolate(&SmoothColor(opaque_white), 0.5)
        .0
        .into();
    assert!((mid.r - 1.0).abs() < 1e-3, "r={}", mid.r);
    assert!((mid.g - 1.0).abs() < 1e-3, "g={}", mid.g);
    assert!((mid.b - 1.0).abs() < 1e-3, "b={}", mid.b);
    assert!((mid.a - 0.5).abs() < 1e-3, "a={}", mid.a);

    let reverse: gpui::Rgba = SmoothColor(opaque_white)
        .interpolate(&transparent, 0.5)
        .0
        .into();
    assert!((reverse.r - 1.0).abs() < 1e-3);
    assert!((reverse.g - 1.0).abs() < 1e-3);
    assert!((reverse.b - 1.0).abs() < 1e-3);
    assert!((reverse.a - 0.5).abs() < 1e-3);

    let red = SmoothColor(gpui::red());
    let blue = SmoothColor(gpui::blue());
    let rgb_mid: gpui::Rgba = red.interpolate(&blue, 0.5).0.into();
    assert!(rgb_mid.g < 1e-3, "unexpected hue sweep green={}", rgb_mid.g);
    assert!((rgb_mid.r - 0.5).abs() < 1e-3);
    assert!((rgb_mid.b - 0.5).abs() < 1e-3);
}

#[test]
fn every_control_comes_in_one_size() {
    // Every labelled button kind: dialog footers, toolbars and rows share it.
    for mut btn in [
        primary_button("probe-primary"),
        secondary_button("probe-secondary"),
        ghost_button("probe-ghost"),
        super::destructive_button("probe-destructive"),
        super::removal_button("probe-removal"),
    ] {
        let style = btn.style();
        assert_eq!(height_of(style), Some(CONTROL_HEIGHT));
        assert_eq!(px_of(style.text.font_size), Some(TYPE_SECONDARY));
        assert_eq!(style.padding.left, Some(px(12.0).into()));
        assert_eq!(style.padding.right, style.padding.left);
    }
    assert_eq!(CONTROL_HEIGHT, px(28.0));
    // An icon-only button is a circle of the same height.
    assert_eq!(
        height_of(icon_button("probe-icon").style()),
        Some(CONTROL_HEIGHT)
    );
}

#[test]
fn the_solid_destructive_keeps_a_legible_white_label() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        for face in [
            rush.danger_fill,
            rush.danger_fill_hover,
            rush.danger_fill_press,
        ] {
            let ratio = contrast_ratio(gpui::white(), face);
            assert!(
                ratio >= 4.5,
                "white on destructive {ratio:.2} (dark={})",
                rush.is_dark
            );
        }
        assert_ne!(rush.danger_fill, rush.danger_fill_hover);
        assert_ne!(rush.danger_fill_hover, rush.danger_fill_press);
    }
}

#[test]
fn disclosure_rows_open_their_part_under_the_label() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        for open in [false, true] {
            let mut row = super::disclosure_row("checks", "Checks", "3 passing", open, &rush);
            let style = row.style();
            // A control's height, no rule, and no face until hovered.
            assert_eq!(height_of(style), Some(super::CONTROL_HEIGHT));
            assert!(style.border_widths.top.is_none() && style.border_widths.bottom.is_none());
            assert!(style.background.is_none());
            // The hover fill reaches past the text edge by the row's own inset.
            assert_eq!(style.margin.left, Some(gpui::Length::from(px(-8.0))));
            assert_eq!(style.padding.left, Some(px(8.0).into()));
        }
    }
    assert_eq!(
        super::disclosure_icon(false),
        gpui_kit_assets::IconName::ChevronRight
    );
    assert_eq!(
        super::disclosure_icon(true),
        gpui_kit_assets::IconName::ChevronDown
    );
    // The opened part starts where the label does: past the chevron and the gap.
    assert_eq!(super::DISCLOSURE_INSET, ICON_MD + px(8.0));
}

#[test]
fn meta_row_drops_blank_entries_and_uses_muted_text() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        assert!(super::meta_row(["", "   "], &rush).is_none());
        let mut row = super::meta_row(["Dino", "", "1 task", "   ", "2 occurrences"], &rush)
            .expect("non-empty meta row");
        assert_eq!(row.style().text.color, Some(rush.text_muted));
    }
}

#[test]
fn a_choice_card_is_one_quiet_group_whose_rows_fill_only_when_ticked() {
    use super::{CHOICE_CARD_MAX_WIDTH, ChoicePick, LIST_ROW_HEIGHT, choice_card, choice_row};
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut card = choice_card("probe-card", &rush);
        let style = card.style();
        assert_eq!(
            style.background.as_ref().and_then(|bg| bg.color()),
            Some(rush.inset().into())
        );
        assert!(style.border_color.is_none(), "its fill is all its frame");
        assert_eq!(px_of(style.corner_radii.top_left), Some(RADIUS_LG));
        assert_eq!(
            style.max_size.width,
            Some(gpui::Length::Definite(CHOICE_CARD_MAX_WIDTH.into()))
        );

        for (pick, filled) in [
            (ChoicePick::Answer, false),
            (ChoicePick::Tick(false), false),
            (ChoicePick::Tick(true), true),
        ] {
            let mut row = choice_row("probe-row", "Yes", None, false, pick, &rush);
            let style = row.style();
            assert_eq!(style.background.is_some(), filled, "{pick:?}");
            assert!(style.border_color.is_none(), "a row is never a card");
            assert_eq!(
                style.min_size.height,
                Some(gpui::Length::Definite(LIST_ROW_HEIGHT.into()))
            );
        }
    }
}

// Failure cases: every column gets the same share however long its text, numbers sit on the
// left, a short cell wraps to make room for its neighbours, or a long one wraps into a sliver
// before the table scrolls.
#[test]
fn a_table_sizes_columns_by_their_text() {
    use super::table_columns;
    let owned = |cells: &[&str]| cells.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let headers = owned(&["Hạng mục", "Kết quả", "Chi phí", "Bắt đầu"]);
    let rows = vec![
        owned(&[
            "CPU",
            "Giới hạn tương đương 8 core, chưa bị throttling",
            "$4.21",
            "05:12",
        ]),
        owned(&[
            "API xác thực qua CLI",
            "`401 Invalid signature`",
            "-12%",
            "05:20",
        ]),
        owned(&[
            "RAM",
            "[318 MB / 8 GB](https://example.com/ram)",
            "",
            "128K",
        ]),
    ];
    let columns = table_columns(&headers, &rows);
    assert_eq!(columns.len(), 4);
    for column in &columns {
        assert!(column.min <= column.max, "{column:?}");
    }
    assert!(
        columns[1].max > columns[0].max,
        "the long column gets more room"
    );
    assert!(columns[0].max > columns[2].max);
    assert_eq!(
        columns.iter().map(|c| c.numeric).collect::<Vec<_>>(),
        [false, false, true, true],
        "amounts, shares and times line up right; an empty cell does not count"
    );
    // A link's address and code markers take no room.
    let link_only = table_columns(
        &owned(&["A"]),
        &[owned(&["[ok](https://example.com/a/long/path)"])],
    );
    assert!(link_only[0].max < gpui::px(60.0), "{:?}", link_only[0]);

    // Short text keeps its one line whatever its neighbours hold; a longer one wraps, but never
    // into a sliver, and more loosely once the table scrolls anyway.
    assert_eq!(columns[0].min, columns[0].max, "{:?}", columns[0]);
    for short in [&columns[2], &columns[3]] {
        assert_eq!(short.roomy, short.max, "{short:?}");
    }
    assert!(columns[1].min >= gpui::px(200.0) && columns[1].min < columns[1].roomy);
    assert!(columns[1].roomy < columns[1].max);
    // To fit the chat a header may wrap over its shorter cells; in a table that scrolls it keeps
    // its one line.
    let tokens = &table_columns(&owned(&["Token đầu vào"]), &[owned(&["182,340"])])[0];
    assert!(
        tokens.min < tokens.roomy && tokens.roomy == tokens.max,
        "{tokens:?}"
    );
    // Only single words are held to one line outright.
    assert_eq!(
        columns.iter().map(|c| c.one_word).collect::<Vec<_>>(),
        [false, false, false, false],
        "each of these headers or cells holds a space"
    );
    let model = &table_columns(&owned(&["Model"]), &[owned(&["claude-opus-5-5"])])[0];
    assert!(model.one_word && model.min == model.max);
    // A path too long to hold its column open may break.
    let path = &table_columns(
        &owned(&["Path"]),
        &[owned(&["a/very/long/".repeat(12).as_str()])],
    )[0];
    assert!(!path.one_word && path.min < path.max, "{path:?}");
}

#[test]
fn a_table_fades_only_the_sides_that_hold_more() {
    use super::sideways::more_beside;
    let (at, room) = (|x: f32| gpui::px(-x), gpui::px(120.0));
    assert_eq!(
        more_beside(at(0.0), gpui::px(0.0)),
        (false, false),
        "it fits"
    );
    assert_eq!(more_beside(at(0.0), room), (false, true));
    assert_eq!(more_beside(at(60.0), room), (true, true));
    assert_eq!(more_beside(at(120.0), room), (true, false));
}

#[test]
fn shadows_rise_from_lift_to_float_in_the_neutrals_tint() {
    let reach = |shadows: &[gpui::BoxShadow]| {
        shadows
            .iter()
            .map(|shadow| f32::from(shadow.blur_radius))
            .fold(0.0, f32::max)
    };
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let (control, lift, float) = (
            rush.shadow_control(),
            rush.shadow_lift(),
            rush.shadow_float(),
        );
        // The higher a layer floats, the wider its light falls.
        assert!(reach(&control) < reach(&lift) && reach(&lift) < reach(&float));
        // Light falls from above, never sideways, and stays soft.
        for shadow in lift.iter().chain(&float) {
            assert_eq!(shadow.offset.x, px(0.0));
            assert!(shadow.offset.y >= px(0.0));
            assert!(shadow.color.a <= 0.4, "{shadow:?}");
        }
    }
}

#[test]
fn a_dialog_stands_out_from_the_page_it_dims() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let dimmed = relative_luminance(over(rush.scrim(), rush.canvas));
        assert!(dimmed < relative_luminance(rush.canvas));
        assert!(dimmed < relative_luminance(rush.raised));
        // The page stays there to come back to.
        assert!(rush.scrim().a < 0.6);
    }
}

#[test]
fn a_portraits_light_stays_a_hint_of_its_colour() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let light = rush.aura(rush.accent);
        assert!(light.iter().all(|shadow| shadow.color.a <= 0.25));
        // No edge: every layer is blurred far wider than it is offset.
        assert!(light.iter().all(|shadow| shadow.offset.y == px(0.0)));
        assert!(light.iter().all(|shadow| shadow.blur_radius >= px(40.0)));
    }
}

#[test]
fn a_segments_thumb_knows_where_every_segment_sits() {
    let segment = |x: f32, width: f32| gpui::Bounds {
        origin: gpui::point(px(x), px(5.0)),
        size: gpui::size(px(width), px(24.0)),
    };
    // The track sits anywhere in the window; spans count from its own left edge.
    let inset = f32::from(super::SEGMENT_INSET);
    let spans = super::segment_spans(
        &[segment(102.0, 40.0), segment(144.0, 64.0)],
        super::SEGMENT_INSET,
    );
    assert_eq!(spans, vec![(inset, 40.0), (inset + 42.0, 64.0)]);
    assert!(super::segment_spans(&[], super::SEGMENT_INSET).is_empty());
}

#[test]
fn a_side_panel_leaves_the_page_the_larger_part_and_never_reflows() {
    use super::{side_panel, side_panel_width};
    for page in [900.0, 1240.0, 1600.0, 2400.0] {
        let width = side_panel_width(px(page));
        assert!((px(340.0)..=px(400.0)).contains(&width));
        assert!(width < px(page) / 2.0, "{page}: {width:?}");
    }
    let width = px(340.0);
    assert!(side_panel(0.0, width, gpui::div()).is_none());
    let shown = |share: f32| {
        let mut panel = side_panel(share, width, gpui::div()).expect("a panel on screen");
        let style = panel.style();
        (style.size.width, style.overflow.x)
    };
    // Half way in, half its width is on screen and the rest is cut.
    assert_eq!(
        shown(0.5),
        (
            Some(gpui::Length::from(px(170.0))),
            Some(gpui::Overflow::Hidden)
        )
    );
    // At rest nothing is cut, so a panel over the page keeps its shadow.
    assert_eq!(shown(1.0), (Some(gpui::Length::from(width)), None));
}

#[test]
fn a_picked_row_is_told_by_its_fill() {
    use gpui::InteractiveElement as _;
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let fill = |selected: bool| {
            let mut row = super::pick_row(gpui::div().id("row"), selected, &rush);
            let style = row.style();
            assert_eq!(px_of(style.corner_radii.top_left), Some(RADIUS_MD));
            style.background.as_ref().and_then(|fill| fill.color())
        };
        assert_eq!(fill(true), Some(rush.selection.into()));
        assert_eq!(fill(false), Some(gpui::transparent_black().into()));
        // Open and hovered rows stay apart from each other and from the page.
        assert_ne!(rush.selection, rush.fill);
        assert_ne!(rush.fill, rush.canvas);
    }
}

// Failure cases: a heading of another height, which a list that counts its lines would cut; a
// highlight that swallows what the line says at its end, or that does not show.
#[test]
fn a_list_to_choose_from_has_one_height_of_line_and_a_highlight_to_read_on() {
    use super::{OPTION_HEIGHT, option_heading, option_note, option_row};
    let height = |style: &mut gpui::StyleRefinement| style.size.height;
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut lit = option_row("lit", "Model", true, true, &rush);
        let mut plain = option_row("plain", "Model", false, false, &rush);
        let mut heading = option_heading(None, "Provider", &rush);
        for line in [lit.style(), plain.style(), heading.style()] {
            assert_eq!(height(line), Some(OPTION_HEIGHT.into()));
        }
        assert_eq!(plain.style().background, None);
        let fill = lit.style().background.as_ref().and_then(|f| f.color());
        assert_eq!(fill, Some(rush.tonal_hover.into()));
        let face = over(rush.tonal_hover, rush.raised);
        assert!(contrast_ratio(face, rush.raised) >= 1.15);
        let said = option_note("Dino", &rush).style().text.color;
        assert!(said.is_some_and(|said| contrast_ratio(said, face) >= 4.5));
    }
}

#[test]
fn text_on_a_lit_stage_keeps_its_contrast_whatever_the_stage_shows() {
    let levels = [0, 128, 255];
    for rush in [RushTheme::light(), RushTheme::dark()] {
        for r in levels {
            for g in levels {
                for b in levels {
                    let [lr, lg, lb] = crate::models::media::picture::light_tone([r, g, b]);
                    let light: Hsla = gpui::Rgba {
                        r: f32::from(lr) / 255.0,
                        g: f32::from(lg) / 255.0,
                        b: f32::from(lb) / 255.0,
                        a: super::STAGE_LIGHT,
                    }
                    .into();
                    let ratio = contrast_ratio(rush.text_muted, over(light, rush.canvas));
                    assert!(ratio >= 4.5, "{ratio:.2} on the light of {r} {g} {b}");
                }
            }
        }
    }
}

#[test]
fn a_dock_floats_over_the_bottom_of_its_stage() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut dock = super::dock([super::dock_number("100%".into(), 44.0, &rush)], &rush);
        let inset = &dock.style().inset;
        assert!(inset.bottom.is_some() && inset.left.is_some() && inset.right.is_some());
        assert!(inset.top.is_none(), "a dock takes no row from the stage");
    }
}

#[test]
fn live_activity_fits_the_available_line_in_both_modes() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        let mut label = super::live_label("Đang đọc tài liệu", &rush);
        assert!(label.style().max_size.width.is_some());
        assert!(contrast_ratio(rush.live_text, rush.canvas) > 3.0);
        let peak = super::activity_peak(&rush);
        assert!(relative_luminance(peak) > relative_luminance(rush.live_text));
        if rush.is_dark {
            assert!(contrast_ratio(peak, rush.canvas) > 3.0);
        } else {
            // Only the moving crest gets this pale. Keep it distinct from both
            // the resting purple and the white page.
            assert!(contrast_ratio(peak, rush.live_text) > 2.5);
            assert!(contrast_ratio(peak, rush.canvas) > 2.0);
        }
        let (red, green, blue) = hsla_to_srgb(peak);
        assert!(blue > red && blue > green);
    }
}

#[test]
fn activity_light_crosses_the_label_once_and_wraps_invisibly() {
    let sample = |t, x| super::sweep_light(super::sweep_center(t), x);
    for x in [0.0, 0.25, 0.5, 0.75, 1.0] {
        assert_eq!(sample(0.0, x), 0.0);
        assert!(sample(1.0, x) < f32::EPSILON);
    }
    for (t, x) in [(0.25, 0.1), (0.5, 0.5), (0.75, 0.9)] {
        assert!(sample(t, x) > 0.99);
        assert!(sample(t, x - 0.2) < sample(t, x));
        assert!(sample(t, x + 0.2) < sample(t, x));
    }
}
