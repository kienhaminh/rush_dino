use gpui::{Hsla, Pixels, Styled, px};
use gpui_base::motion::Interpolate as _;

use super::{CONTROL_HEIGHT, icon_button};
use super::{DotTone, TRY_AGAIN, plain_reason};
use super::{
    FieldControl, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, SmoothColor, TYPE_BODY,
    TYPE_EYEBROW, TYPE_HEADING, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    TypeScale as _, field_control, field_invalid, ghost_button, line_height, primary_button,
    prose_line_height, secondary_button, select_button,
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
                theme.bot_avatar_picker().raised,
            ] {
                let ratio = contrast_ratio(body, surface);
                assert!(ratio >= 3.0, "{} silhouette contrast {ratio:.2}", color.id);
            }
        }
    }
}

#[test]
fn avatar_picker_preserves_the_panel_canvas_and_keeps_the_selection_visible() {
    for theme in [RushTheme::light(), RushTheme::dark()] {
        let picker = theme.bot_avatar_picker();
        assert_eq!(picker.canvas, theme.canvas);
        assert_ne!(picker.raised, picker.canvas);
        assert!(contrast_ratio(picker.accent, picker.raised) >= 3.0);
    }
}

#[test]
fn dark_theme_meets_wcag_contrast_targets() {
    let t = RushTheme::dark();
    let worst = t.surface;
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
        assert!(ratio >= 5.6, "{name} contrast {ratio:.2} < 5.6");
    }
    // Primary actions wear the indigo accent (DESIGN_RULES.md).
    assert_eq!(t.primary, t.accent);
}

#[test]
fn light_theme_meets_wcag_contrast_floors() {
    let t = RushTheme::light();
    let worst = t.item;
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
        assert!(ratio >= 4.2, "{name} contrast {ratio:.2} < 4.2");
    }
    // Primary actions wear the indigo accent (DESIGN_RULES.md).
    assert_eq!(t.primary, t.accent);
}

#[test]
fn scales_and_line_heights_are_strictly_ordered() {
    for pair in [RADIUS_SM, RADIUS_MD, RADIUS_LG, RADIUS_PILL].windows(2) {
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
    for size in type_sizes {
        assert!(line_height(size) > size, "a line is taller than {size:?}");
    }
    for size in [TYPE_MICRO, TYPE_SECONDARY, TYPE_BODY, TYPE_HEADLINE] {
        assert!(
            prose_line_height(size) >= line_height(size),
            "prose line is at least UI line for {size:?}"
        );
    }

    let mut probe = gpui::div().type_size(TYPE_SECONDARY);
    let style = probe.style().clone();
    assert_eq!(style.text.font_size, Some(TYPE_SECONDARY.into()));
    assert_eq!(
        style.text.line_height,
        Some(line_height(TYPE_SECONDARY).into())
    );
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

#[derive(Default)]
struct ProbeField {
    style: gpui::StyleRefinement,
}

impl FieldControl for ProbeField {
    fn set_disabled(self, _disabled: bool) -> Self {
        self
    }
}

impl Styled for ProbeField {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

impl gpui_component::Sizable for ProbeField {
    fn with_size(self, _size: impl Into<gpui_component::Size>) -> Self {
        self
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
fn form_controls_share_one_height() {
    let rush = RushTheme::light();
    let mut field = field_control(ProbeField::default());
    assert_eq!(height_of(field.style()), Some(CONTROL_HEIGHT));
    let mut select = select_button("probe-select", "Every day", &rush);
    assert_eq!(height_of(select.style()), Some(CONTROL_HEIGHT));
    for mut btn in [
        primary_button("probe-primary"),
        secondary_button("probe-secondary"),
        ghost_button("probe-ghost"),
        super::destructive_button("probe-destructive"),
        super::removal_button("probe-removal"),
    ] {
        assert_eq!(height_of(btn.style()), Some(CONTROL_HEIGHT));
    }
    assert_eq!(
        height_of(icon_button("probe-icon").style()),
        Some(CONTROL_HEIGHT)
    );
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
    assert_eq!(TRY_AGAIN, "Try again");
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
            let text = super::growing_field(Textarea::new(&self.1));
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

// Failure case: the keys follow each label, so they start at a different place on every line.
#[cfg(feature = "visual-snapshot")]
#[gpui::test]
fn the_keys_of_a_menu_stand_in_one_column(cx: &mut gpui::TestAppContext) {
    use gpui_component::menu::PopupMenu;
    cx.update(|cx| {
        gpui_component::init(cx);
        super::init_theme(cx);
    });
    let (_, cx) = cx.add_window_view(|window, cx| {
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            menu.min_w(px(200.0))
                .item(super::menu_item("Cut", None, "⌘X"))
                .item(super::menu_item("Copy files here…", None, "⌘O"))
        });
        gpui_component::Root::new(menu, window, cx)
    });
    cx.run_until_parked();
    let [cut, copy] = ["keys-⌘X", "keys-⌘O"].map(|keys| cx.debug_bounds(keys).unwrap());
    assert_eq!(cut.right(), copy.right());
    assert!(cut.left() > px(140.0));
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
fn meta_row_drops_blank_entries_and_uses_muted_text() {
    for rush in [RushTheme::light(), RushTheme::dark()] {
        assert!(super::meta_row(["", "   "], &rush).is_none());
        let mut row = super::meta_row(["Dino", "", "1 task", "   ", "2 occurrences"], &rush)
            .expect("non-empty meta row");
        assert_eq!(row.style().text.color, Some(rush.text_muted));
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
fn a_segments_thumb_knows_where_every_segment_sits() {
    let segment = |x: f32, width: f32| gpui::Bounds {
        origin: gpui::point(px(x), px(5.0)),
        size: gpui::size(px(width), px(24.0)),
    };
    // The track sits anywhere in the window; spans count from its own left edge.
    let spans = super::segment_spans(&[segment(102.0, 40.0), segment(144.0, 64.0)]);
    let inset = f32::from(super::SEGMENT_INSET);
    assert_eq!(spans, vec![(inset, 40.0), (inset + 42.0, 64.0)]);
    assert!(super::segment_spans(&[]).is_empty());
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
