//! What shows through the main window's frame (the app sidebar and the rows at its top): the
//! system's Liquid Glass on macOS 26 and later, the blurred desktop under a `chrome` tint on older
//! macOS, and opaque `chrome` everywhere else, in full screen, or while the system reduces
//! transparency. The `canvas` work area and the items on it stay opaque: glass belongs to
//! navigation and controls, never to what they show.

use gpui::{App, Global, Window, WindowBackgroundAppearance};

use crate::glass::Glass;

/// `chrome` tint opacity over the blurred desktop. The lowest values that keep text and
/// muted text at 4.5:1 and icons at 3:1 over any backdrop, black and white included.
pub const CHROME_TINT_ALPHA_DARK: f32 = 0.84;
pub const CHROME_TINT_ALPHA_LIGHT: f32 = 0.92;

/// What lies under the window's frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// Nothing: the frame is a plain surface.
    #[default]
    Opaque,
    /// The desktop, blurred, under a `chrome` tint.
    Blurred,
    /// A sheet of the system's glass, which the frame adds no colour to.
    Glass,
}

/// The app window's own backdrop. Only that window opts in ([`enable`]); snapshot windows stay
/// opaque.
#[derive(Default)]
struct WindowFrame {
    backdrop: Backdrop,
    glass: Option<Glass>,
}

impl Global for WindowFrame {}

/// The rule, from what the system has and asks for. A full screen window has no desktop behind
/// it, so glass there would only be grey.
pub fn backdrop(
    on_macos: bool,
    has_glass: bool,
    reduces_transparency: bool,
    fullscreen: bool,
) -> Backdrop {
    match (on_macos && !reduces_transparency, has_glass, fullscreen) {
        (false, ..) | (true, true, true) => Backdrop::Opaque,
        (true, true, false) => Backdrop::Glass,
        (true, false, _) => Backdrop::Blurred,
    }
}

pub fn chrome_tint_alpha(is_dark: bool) -> f32 {
    if is_dark {
        CHROME_TINT_ALPHA_DARK
    } else {
        CHROME_TINT_ALPHA_LIGHT
    }
}

/// What lies under the window's frame now (read by the theme).
pub fn current(cx: &App) -> Backdrop {
    #[cfg(feature = "visual-snapshot")]
    if let Some(pretended) = cx.try_global::<Pretended>() {
        return pretended.0;
    }
    cx.try_global::<WindowFrame>()
        .map_or(Backdrop::Opaque, |frame| frame.backdrop)
}

/// Opts the app window in and applies the current system setting.
pub fn enable(window: &mut Window, cx: &mut App) {
    cx.set_global(WindowFrame {
        backdrop: Backdrop::Opaque,
        glass: Glass::offered(),
    });
    refresh(window, cx);
}

/// What a capture draws the frame over.
#[cfg(feature = "visual-snapshot")]
struct Pretended(Backdrop);

#[cfg(feature = "visual-snapshot")]
impl Global for Pretended {}

/// Draws the frame as if over `backdrop`, for a capture that paints what stands in for it.
#[cfg(feature = "visual-snapshot")]
pub fn pretend(backdrop: Backdrop, cx: &mut App) {
    cx.set_global(Pretended(backdrop));
    let preference = crate::theme::RushTheme::global(cx).preference;
    crate::theme::apply_appearance(preference, None, cx);
}

/// Re-reads Reduce transparency (on window activation) and full screen, changes what lies under
/// the frame, and follows Reduce Motion and the accent picked for the whole Mac. A window that never opted in (screenshot windows, which
/// set their own motion) is left alone.
pub fn refresh(window: &mut Window, cx: &mut App) {
    let Some(frame) = cx.try_global::<WindowFrame>() else {
        return;
    };
    let (was, glass) = (frame.backdrop, frame.glass.clone());
    crate::theme::sync_reduce_motion(cx);
    let recolored = crate::theme::accent::follow_system(cx);
    let now = backdrop(
        cfg!(target_os = "macos"),
        glass.is_some(),
        system_reduces_transparency(),
        window.is_fullscreen(),
    );
    if now == was {
        if recolored {
            let preference = crate::theme::RushTheme::global(cx).preference;
            crate::theme::apply_appearance(preference, Some(window), cx);
            window.refresh();
        }
        return;
    }
    cx.set_global(WindowFrame {
        backdrop: now,
        glass: glass.clone(),
    });
    window.set_background_appearance(match now {
        Backdrop::Opaque => WindowBackgroundAppearance::Opaque,
        Backdrop::Blurred => WindowBackgroundAppearance::Blurred,
        Backdrop::Glass => WindowBackgroundAppearance::Transparent,
    });
    if let Some(glass) = &glass {
        if now == Backdrop::Glass {
            lay(glass, window, cx);
        } else {
            glass.lift();
        }
    }
    #[cfg(target_os = "macos")]
    crate::toolbar_glass::enable(window, now == Backdrop::Glass, cx);
    let preference = crate::theme::RushTheme::global(cx).preference;
    crate::theme::apply_appearance(preference, Some(window), cx);
    window.refresh();
}

/// The app went light or dark: its sheet of glass goes with it, whatever the system is.
pub fn follow(is_dark: bool, cx: &App) {
    if let Some(glass) = cx
        .try_global::<WindowFrame>()
        .and_then(|frame| frame.glass.as_ref())
    {
        glass.follow(is_dark);
    }
}

#[cfg(target_os = "macos")]
fn lay(glass: &Glass, window: &Window, cx: &App) {
    if let Some(native) = crate::glass::native_window(window) {
        glass.lie_under(&native, crate::theme::RushTheme::global(cx).is_dark);
    }
}

#[cfg(not(target_os = "macos"))]
fn lay(_: &Glass, _: &Window, _: &App) {}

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

    // Failure cases: a frame that lets something through off macOS or while Reduce transparency
    // is on; grey glass in full screen; glass asked of a macOS that has none.
    #[test]
    fn the_frame_lets_through_what_the_system_has_and_allows() {
        for (on_macos, has_glass, reduces, fullscreen, expected) in [
            (true, true, false, false, Backdrop::Glass),
            (true, true, false, true, Backdrop::Opaque),
            (true, true, true, false, Backdrop::Opaque),
            (true, false, false, false, Backdrop::Blurred),
            (true, false, false, true, Backdrop::Blurred),
            (true, false, true, false, Backdrop::Opaque),
            (false, false, false, false, Backdrop::Opaque),
            (false, false, true, false, Backdrop::Opaque),
        ] {
            assert_eq!(
                backdrop(on_macos, has_glass, reduces, fullscreen),
                expected,
                "macos={on_macos} glass={has_glass} reduces={reduces} full={fullscreen}"
            );
        }
    }

    // Failure cases: the fallback is not exactly the opaque `chrome` token; the frame tints glass.
    #[test]
    fn the_frame_is_chrome_its_tint_or_the_bare_glass() {
        for theme in [RushTheme::dark(), RushTheme::light()] {
            assert_eq!(theme.chrome_frame(), theme.chrome);
            let on = |backdrop| RushTheme { backdrop, ..theme };
            let blurred = on(Backdrop::Blurred).chrome_frame();
            assert_eq!(blurred.alpha(1.0), theme.chrome);
            assert!((blurred.a - chrome_tint_alpha(theme.is_dark)).abs() < 1e-6);
            assert_eq!(on(Backdrop::Glass).chrome_frame().a, 0.0);

            // Only glass changes what is drawn on the frame.
            for plain in [theme, on(Backdrop::Blurred)] {
                assert_eq!(plain.on_frame(), plain);
            }
            let glass = on(Backdrop::Glass);
            assert_eq!(glass.on_frame(), glass.on_glass());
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
                backdrop: Backdrop::Blurred,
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
