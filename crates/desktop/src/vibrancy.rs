//! macOS window vibrancy for the `chrome` frame: the header row, app sidebar and
//! page sidebars show the blurred desktop through a `chrome` tint; the `canvas` work area,
//! items and floating layers stay opaque. Falls back to opaque `chrome` when the system
//! reduces transparency. The menu bar's panel is another matter: a window of its own on a sheet of
//! the system's glass (`menu_bar`, [`crate::theme::RushTheme::on_glass`]).

use gpui::{App, Global, Window, WindowBackgroundAppearance};

/// `chrome` tint opacity over the blurred desktop. The lowest values that keep text and
/// muted text at 4.5:1 and icons at 3:1 over any backdrop, black and white included.
pub const CHROME_TINT_ALPHA_DARK: f32 = 0.84;
pub const CHROME_TINT_ALPHA_LIGHT: f32 = 0.92;

/// Whether the window is allowed to use vibrancy (only the real app window opts in; snapshot
/// windows stay opaque), and whether it is on right now.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ChromeVibrancy {
    pub allowed: bool,
    pub on: bool,
}

impl Global for ChromeVibrancy {}

/// The rule: translucent chrome only on macOS, and never while the system reduces
/// transparency.
pub fn chrome_vibrancy(on_macos: bool, reduces_transparency: bool) -> bool {
    on_macos && !reduces_transparency
}

pub fn chrome_tint_alpha(is_dark: bool) -> f32 {
    if is_dark {
        CHROME_TINT_ALPHA_DARK
    } else {
        CHROME_TINT_ALPHA_LIGHT
    }
}

/// Whether chrome is translucent now (read by the theme).
pub fn is_on(cx: &App) -> bool {
    cx.try_global::<ChromeVibrancy>().is_some_and(|v| v.on)
}

/// Opts the app window in and applies the current system setting.
pub fn enable(window: &mut Window, cx: &mut App) {
    cx.set_global(ChromeVibrancy {
        allowed: true,
        on: false,
    });
    refresh(window, cx);
}

/// Re-reads Reduce transparency (on window activation) and switches between blurred and
/// opaque, and follows Reduce Motion. A window that never opted in (screenshot windows, which
/// set their own motion) is left alone.
pub fn refresh(window: &mut Window, cx: &mut App) {
    let Some(current) = cx.try_global::<ChromeVibrancy>().copied() else {
        return;
    };
    if !current.allowed {
        return;
    }
    crate::theme::sync_reduce_motion(cx);
    let on = chrome_vibrancy(cfg!(target_os = "macos"), system_reduces_transparency());
    if on == current.on {
        return;
    }
    cx.set_global(ChromeVibrancy { allowed: true, on });
    window.set_background_appearance(if on {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    });
    let preference = crate::theme::RushTheme::global(cx).preference;
    crate::theme::apply_appearance(preference, Some(window), cx);
    window.refresh();
}

#[cfg(target_os = "macos")]
fn system_reduces_transparency() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

#[cfg(not(target_os = "macos"))]
fn system_reduces_transparency() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::RushTheme;
    use gpui::{Hsla, Rgba};

    // Failure case: translucent chrome off macOS or while Reduce transparency is on.
    #[test]
    fn chrome_is_translucent_only_on_macos_without_reduce_transparency() {
        assert!(chrome_vibrancy(true, false));
        assert!(!chrome_vibrancy(true, true));
        assert!(!chrome_vibrancy(false, false));
        assert!(!chrome_vibrancy(false, true));
    }

    // Failure case: the fallback is not exactly the opaque `chrome` token.
    #[test]
    fn opaque_chrome_is_the_chrome_token_and_vibrant_chrome_is_its_tint() {
        for theme in [RushTheme::dark(), RushTheme::light()] {
            assert_eq!(theme.chrome_frame(), theme.chrome);
            let vibrant = RushTheme {
                chrome_vibrant: true,
                ..theme
            };
            let frame = vibrant.chrome_frame();
            assert_eq!(frame.alpha(1.0), theme.chrome);
            assert!((frame.a - chrome_tint_alpha(theme.is_dark)).abs() < 1e-6);
        }
    }

    fn channel(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(c: Rgba) -> f32 {
        0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn over(top: Hsla, back: Rgba) -> Rgba {
        let t: Rgba = top.into();
        let mix = |f: f32, b: f32| f * t.a + b * (1.0 - t.a);
        Rgba {
            r: mix(t.r, back.r),
            g: mix(t.g, back.g),
            b: mix(t.b, back.b),
            a: 1.0,
        }
    }

    // Failure case: a desktop behind the window makes chrome text or icons unreadable.
    #[test]
    fn chrome_text_and_icons_stay_readable_over_any_desktop() {
        let backdrops = [
            (0.0, 0.0, 0.0),
            (1.0, 1.0, 1.0),
            (1.0, 0.0, 0.0),
            (0.0, 0.0, 1.0),
            (1.0, 1.0, 0.0),
            (0.0, 0.8, 0.0),
        ];
        for theme in [RushTheme::dark(), RushTheme::light()] {
            let frame = RushTheme {
                chrome_vibrant: true,
                ..theme
            }
            .chrome_frame();
            for (r, g, b) in backdrops {
                let ground = over(frame, Rgba { r, g, b, a: 1.0 });
                for (name, color, min) in [
                    ("text", theme.text, 4.5),
                    ("text_muted", theme.text_muted, 4.5),
                    ("icon", theme.icon, 3.0),
                ] {
                    let ratio = contrast(color.into(), ground);
                    assert!(
                        ratio >= min,
                        "dark={} {name} over ({r},{g},{b}): {ratio:.2} < {min}",
                        theme.is_dark
                    );
                }
            }
        }
    }
}
