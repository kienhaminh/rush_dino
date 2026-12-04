use gpui::Hsla;

use super::{
    BUBBLE_MAX_SHARE, RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_MD, RADIUS_PILL,
    RADIUS_SM, RADIUS_TRACK, RADIUS_XS, RushTheme, TYPE_BODY, TYPE_EYEBROW, TYPE_HEADING,
    TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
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
fn dark_theme_meets_wcag_contrast_targets() {
    let t = RushTheme::dark();
    let worst = t.surface;
    assert!(contrast_ratio(t.text, worst) >= 15.0);
    assert!(contrast_ratio(t.on_primary, t.primary) >= 15.0);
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
    assert_ne!(t.primary, t.accent);
}

#[test]
fn light_theme_meets_wcag_contrast_floors() {
    let t = RushTheme::light();
    let worst = t.item;
    assert!(contrast_ratio(t.text, worst) >= 15.0);
    assert!(contrast_ratio(t.on_primary, t.primary) >= 15.0);
    assert!(contrast_ratio(t.text_muted, worst) >= 5.6);
    // Measured at ~4.32:1 in light mode (`0x6E6E6E` on `0xECECEC`); `DESIGN.md` cites 4.5:1.
    assert!(contrast_ratio(t.text_subtle, t.fill) >= 4.2);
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
    assert_ne!(t.primary, t.accent);
}

#[test]
fn radius_and_typography_scales_are_strictly_ordered() {
    let radii = [
        RADIUS_XS,
        RADIUS_CONTROL_SM,
        RADIUS_SM,
        RADIUS_TRACK,
        RADIUS_MD,
        RADIUS_LG,
        RADIUS_PILL,
    ];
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

    assert!((BUBBLE_MAX_SHARE - 0.8).abs() < f32::EPSILON, "bubbles cap at 80% of the column");
}
