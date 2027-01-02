use gpui::{Hsla, Pixels, Styled, px};
use gpui_base::motion::Interpolate as _;

#[cfg(feature = "visual-snapshot")]
use super::CONTROL_HEIGHT;
use super::{
    DotTone, FieldControl, RADIUS_LG, RushTheme, SmoothColor, TRY_AGAIN, TYPE_SECONDARY, accent,
    field_control, field_invalid, field_look, plain_reason, style_field_area,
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

#[derive(Default)]
struct ProbeField {
    style: gpui::StyleRefinement,
    size: Option<gpui_component::Size>,
}

impl FieldControl for ProbeField {}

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
fn theme_palettes_interactive_states_and_accents_meet_wcag_contrast() {
    for (t, worst, color_floor) in [
        (RushTheme::dark(), RushTheme::dark().surface, 5.6),
        (RushTheme::light(), RushTheme::light().item, 4.2),
    ] {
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
        assert_eq!(t.primary, t.accent);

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

        for face in [t.danger_fill, t.danger_fill_hover, t.danger_fill_press] {
            let ratio = contrast_ratio(gpui::white(), face);
            assert!(
                ratio >= 4.5,
                "white on destructive {ratio:.2} (dark={})",
                t.is_dark
            );
        }
        assert_ne!(t.danger_fill, t.danger_fill_hover);
        assert_ne!(t.danger_fill_hover, t.danger_fill_press);

        let attention = DotTone::Attention.color(&t);
        assert_eq!(attention, t.attention_fill);
        for other in [DotTone::Ok, DotTone::Live, DotTone::Bad] {
            assert_ne!(attention, other.color(&t), "{other:?}");
        }
        for surface in [t.canvas, t.item, t.raised] {
            assert!(contrast_ratio(attention, surface) >= 3.0);
        }

        for color in super::BOT_AVATAR_COLORS {
            let paint = color.paint(t.is_dark);
            assert_eq!(paint.on_fill, if t.is_dark { 0x000000 } else { 0xFFFFFF });
            let foreground = contrast_ratio(super::hex(paint.on_fill), super::hex(paint.fill));
            assert!(
                foreground >= 4.5,
                "{} accent contrast {foreground:.2}",
                color.id
            );
            let body = super::hex(paint.fill);
            for surface in [t.chrome, t.selection, t.fill, t.canvas, t.raised] {
                let ratio = contrast_ratio(body, surface);
                assert!(ratio >= 3.0, "{} silhouette contrast {ratio:.2}", color.id);
            }
        }
    }
}

#[test]
fn glass_sidebar_option_list_segments_and_invalid_fields_keep_contrast() {
    use super::{OPTION_HEIGHT, option_heading, option_note, option_row};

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
        // Sidebar destinations stay legible and unruled.
        for selected in [false, true] {
            let mut row = super::sidebar_row("destination", selected, &theme);
            let style = row.style();
            assert!(style.border_widths.top.is_none() && style.border_widths.bottom.is_none());
            let face = if selected {
                theme.selection
            } else {
                theme.chrome
            };
            assert_eq!(
                style.background.as_ref().and_then(|bg| bg.color()),
                selected.then_some(theme.selection.into())
            );
            let label = style.text.color.expect("explicit sidebar text color");
            assert!(contrast_ratio(label, face) >= 4.5);
        }

        // Words on glass read over what shines through and nothing opaque covers it.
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

        // Segmented chosen segment sits above its track on every surface.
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

        // Invalid field edge is danger and reads >= 3:1 against the field face.
        let mut invalid = field_invalid(ProbeField::default(), true, &theme);
        assert_eq!(invalid.style().border_color, Some(theme.danger));
        let mut valid = field_invalid(ProbeField::default(), false, &theme);
        assert_eq!(valid.style().border_color, None);
        for surface in [theme.canvas, theme.raised] {
            let face = over(theme.field_face(), surface);
            let ratio = contrast_ratio(theme.danger, face);
            assert!(ratio >= 3.0, "invalid edge {ratio:.2} on {face:?}");
        }

        // Option list lines share one height and legible highlight.
        let mut lit = option_row("lit", "Model", true, true, &theme);
        let mut plain = option_row("plain", "Model", false, false, &theme);
        let mut heading = option_heading(None, "Provider", &theme);
        for line in [lit.style(), plain.style(), heading.style()] {
            assert_eq!(line.size.height, Some(OPTION_HEIGHT.into()));
        }
        assert_eq!(plain.style().background, None);
        let fill = lit.style().background.as_ref().and_then(|f| f.color());
        assert_eq!(fill, Some(theme.tonal_hover.into()));
        let face = over(theme.tonal_hover, theme.raised);
        assert!(contrast_ratio(face, theme.raised) >= 1.15);
        let said = option_note("Dino", &theme).style().text.color;
        assert!(said.is_some_and(|said| contrast_ratio(said, face) >= 4.5));
    }
}

#[test]
fn lit_stage_and_live_activity_preserve_contrast_in_both_modes() {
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

        let mut label = super::live_label("Đang đọc tài liệu", &rush);
        assert!(label.style().max_size.width.is_some());
        assert!(contrast_ratio(rush.live_text, rush.canvas) > 3.0);
        let peak = super::activity_peak(&rush);
        assert!(relative_luminance(peak) > relative_luminance(rush.live_text));
        if rush.is_dark {
            assert!(contrast_ratio(peak, rush.canvas) > 3.0);
        } else {
            assert!(contrast_ratio(peak, rush.live_text) > 2.5);
            assert!(contrast_ratio(peak, rush.canvas) > 2.0);
        }
        let (red, green, blue) = hsla_to_srgb(peak);
        assert!(blue > red && blue > green);
    }
}

#[test]
fn field_controls_and_multiline_areas_share_face_alignment_and_placeholder_contrast() {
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
    assert_eq!(px_of(style.text.font_size), Some(TYPE_SECONDARY));
}

#[test]
fn activity_sweep_and_thinking_dots_stay_bounded_and_ordered() {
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

    for step in 0..=20 {
        let t = step as f32 / 20.0;
        for i in 0..3 {
            let opacity = super::thinking_dot_opacity(t, i);
            assert!((0.30..=1.0).contains(&opacity));
        }
    }
    let peak = |i: usize| super::thinking_dot_opacity(0.275 + i as f32 * 0.18, i);
    for i in 0..3 {
        assert!(peak(i) > 0.99);
    }
    assert!(super::thinking_dot_opacity(0.275, 0) > super::thinking_dot_opacity(0.275, 1));
    assert!(super::thinking_dot_opacity(0.275, 1) > super::thinking_dot_opacity(0.275, 2));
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
fn plain_reason_rewrites_http_network_and_provider_errors() {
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
    assert_eq!(
        plain_reason("The bot is paused.\ndetail"),
        "The bot is paused."
    );
    assert_eq!(plain_reason("  "), "Something went wrong.");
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
fn color_text_round_trips_hex_and_alpha_without_rounding_drift() {
    for text in ["#16a34a", "#4f46e5", "#f9fafb", "#00000080"] {
        let color = gpui::Rgba::try_from(text).unwrap().into();
        assert_eq!(super::color_text(color), text);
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

// Failure cases: every column gets the same share however long its text, numbers sit on the
// left, a short cell wraps to make room for its neighbours, or a long one wraps into a sliver
// before the table scrolls.
#[test]
fn table_columns_sizes_wraps_and_classifies_numeric_and_path_cells() {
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
    let link_only = table_columns(
        &owned(&["A"]),
        &[owned(&["[ok](https://example.com/a/long/path)"])],
    );
    assert!(link_only[0].max < gpui::px(60.0), "{:?}", link_only[0]);

    assert_eq!(columns[0].min, columns[0].max, "{:?}", columns[0]);
    for short in [&columns[2], &columns[3]] {
        assert_eq!(short.roomy, short.max, "{short:?}");
    }
    assert!(columns[1].min >= gpui::px(200.0) && columns[1].min < columns[1].roomy);
    assert!(columns[1].roomy < columns[1].max);
    let tokens = &table_columns(&owned(&["Token đầu vào"]), &[owned(&["182,340"])])[0];
    assert!(
        tokens.min < tokens.roomy && tokens.roomy == tokens.max,
        "{tokens:?}"
    );
    assert_eq!(
        columns.iter().map(|c| c.one_word).collect::<Vec<_>>(),
        [false, false, false, false],
        "each of these headers or cells holds a space"
    );
    let model = &table_columns(&owned(&["Model"]), &[owned(&["claude-opus-5-5"])])[0];
    assert!(model.one_word && model.min == model.max);
    let path = &table_columns(
        &owned(&["Path"]),
        &[owned(&["a/very/long/".repeat(12).as_str()])],
    )[0];
    assert!(!path.one_word && path.min < path.max, "{path:?}");
}

#[test]
fn more_beside_reports_only_overflowing_horizontal_sides() {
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
fn segment_spans_computes_track_relative_offsets_and_widths() {
    let segment = |x: f32, width: f32| gpui::Bounds {
        origin: gpui::point(px(x), px(5.0)),
        size: gpui::size(px(width), px(24.0)),
    };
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
    assert_eq!(
        shown(0.5),
        (
            Some(gpui::Length::from(px(170.0))),
            Some(gpui::Overflow::Hidden)
        )
    );
    assert_eq!(shown(1.0), (Some(gpui::Length::from(width)), None));
}
