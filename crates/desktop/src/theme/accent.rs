//! The accent colour. The app has its own, indigo, and wears it while the Mac's accent is set to
//! Multicolor, which leaves the choice to each app. A colour the user picked for the whole Mac
//! takes its place, moved just as far as its words and marks need to be read.

use gpui::{App, Global, Hsla};

use super::{RushTheme, hex};

/// The colour picked for the whole Mac, as the system draws it in each appearance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accent {
    pub light: Hsla,
    pub dark: Hsla,
}

/// Only the app's own windows follow the system: captures and tests look the same on every Mac.
struct Followed(Option<Accent>);

impl Global for Followed {}

pub(super) fn current(cx: &App) -> Option<Accent> {
    cx.try_global::<Followed>().and_then(|followed| followed.0)
}

/// Reads the system's accent again, and tells whether the theme has to be made anew.
pub(crate) fn follow_system(cx: &mut App) -> bool {
    wear(of_the_system(), cx)
}

/// Dresses the app in `accent`, or in its own with `None`. Follow with
/// [`super::apply_appearance`].
pub fn wear(accent: Option<Accent>, cx: &mut App) -> bool {
    let changed = current(cx) != accent;
    cx.set_global(Followed(accent));
    changed
}

/// What words need against their ground, with a little to spare for rounding.
const WORDS: f32 = 4.6;
/// What a mark needs: a border, a tick, a filled dot.
const MARKS: f32 = 3.05;
/// White reads on the system's own blue, red, purple and pink only just, and a slightly deeper
/// tone settles it. Below this the colour is a light one, and carries dark words.
const TAKES_WHITE: f32 = 2.8;

impl RushTheme {
    /// This theme in another accent. The colours that mean something stay: running, waiting,
    /// done and failed look the same whatever the user likes.
    pub fn with_accent(mut self, accent: Accent) -> Self {
        let (white, black) = (hex(0xFFFFFF), hex(0x000000));
        let (picked, towards_text) = if self.is_dark {
            (accent.dark, white)
        } else {
            (accent.light, black)
        };
        let marks = |color: Hsla| contrast(color, self.canvas) >= MARKS;
        let (fill, on_fill) = if contrast(white, picked) >= TAKES_WHITE {
            let reads = |color: Hsla| contrast(white, color) >= WORDS;
            (move_until(picked, black, reads), white)
        } else {
            (move_until(picked, towards_text, marks), hex(0x131316))
        };
        // On a dark sheet of glass the links and icons need some to spare.
        let [surface, bubble, words] = if self.is_dark {
            [0.2, 0.34, 5.4]
        } else {
            [0.09, 1.0, WORDS]
        };
        // Pressed, a face goes further from its label.
        let deeper = if on_fill == white { black } else { white };
        self.accent = fill;
        self.on_accent = on_fill;
        self.accent_hover = fill.blend(deeper.alpha(0.07));
        self.primary = fill;
        self.on_primary = on_fill;
        self.primary_hover = self.accent_hover;
        self.primary_press = fill.blend(deeper.alpha(0.16));
        self.accent_surface = self.canvas.blend(fill.alpha(surface));
        self.user_bubble = self.canvas.blend(fill.alpha(bubble));
        self.on_user_bubble = if self.is_dark { self.text } else { on_fill };
        let grounds = [
            self.canvas,
            self.surface,
            self.raised,
            self.item,
            self.fill,
            self.selection,
            self.accent_surface,
        ];
        self.accent_text = move_until(fill, towards_text, |color| {
            grounds
                .iter()
                .all(|ground| contrast(color, *ground) >= words)
        });
        self
    }
}

/// `color`, or the first step from it to `end` that is `enough`.
fn move_until(color: Hsla, end: Hsla, enough: impl Fn(Hsla) -> bool) -> Hsla {
    (0..50)
        .map(|step| color.blend(end.alpha(step as f32 * 0.02)))
        .find(|color| enough(*color))
        .unwrap_or(end)
}

pub(super) fn contrast(one: Hsla, other: Hsla) -> f32 {
    let light = |color: Hsla| {
        let color = color.to_rgb();
        let channel = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    };
    let (one, other) = (light(one), light(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// `None` is Multicolor.
#[cfg(target_os = "macos")]
fn of_the_system() -> Option<Accent> {
    use std::cell::Cell;
    use std::rc::Rc;

    use block2::RcBlock;
    use objc2_app_kit::{NSColor, NSColorSpace};
    use objc2_foundation::{NSUserDefaults, ns_string};

    // The system keeps no word for Multicolor: it is that nothing was picked.
    NSUserDefaults::standardUserDefaults().objectForKey(ns_string!("AppleAccentColor"))?;
    let drawn = |dark: bool| {
        let seen = Rc::new(Cell::new(None));
        let see = RcBlock::new({
            let seen = seen.clone();
            move || {
                let color = NSColor::controlAccentColor();
                seen.set(color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()));
            }
        });
        crate::runtime::sandbox::appearance(dark)?.performAsCurrentDrawingAppearance(&see);
        let color = seen.take()?;
        let part = |part: f64| part as f32;
        Some(Hsla::from(gpui::Rgba {
            r: part(color.redComponent()),
            g: part(color.greenComponent()),
            b: part(color.blueComponent()),
            a: 1.0,
        }))
    };
    Some(Accent {
        light: drawn(false)?,
        dark: drawn(true)?,
    })
}

#[cfg(not(target_os = "macos"))]
fn of_the_system() -> Option<Accent> {
    None
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::theme::{DotTone, RushTheme};

    /// The colours System Settings offers, as macOS draws them, light and dark.
    pub(in crate::theme) const OFFERED: [(&str, u32, u32); 8] = [
        ("blue", 0x007AFF, 0x0A84FF),
        ("purple", 0x953D96, 0xA550A7),
        ("pink", 0xF74F9E, 0xF74F9E),
        ("red", 0xE0383E, 0xFF5257),
        ("orange", 0xF7821B, 0xF7821B),
        ("yellow", 0xFFC600, 0xFFC600),
        ("green", 0x62BA46, 0x62BA46),
        ("graphite", 0x989898, 0x8C8C8C),
    ];

    pub(in crate::theme) fn offered(light: u32, dark: u32) -> Accent {
        Accent {
            light: hex(light),
            dark: hex(dark),
        }
    }

    // Failure cases: white words on a yellow button, a tick or a link nobody can see, an accent
    // so far from what was picked that it is another colour.
    #[test]
    fn accent_palette_preserves_hue_and_wcag_contrast_for_all_macos_accents() {
        for (name, light, dark) in OFFERED {
            let accent = offered(light, dark);
            for plain in [RushTheme::light(), RushTheme::dark()] {
                let rush = plain.with_accent(accent);
                let look = format!("{name}, dark={}", rush.is_dark);
                for face in [rush.primary, rush.primary_hover, rush.primary_press] {
                    let ratio = contrast(rush.on_primary, face);
                    assert!(ratio >= 4.5, "{look}: a button's label at {ratio:.2}");
                }
                let ratio = contrast(rush.accent, rush.canvas);
                assert!(ratio >= 3.0, "{look}: a mark at {ratio:.2}");
                let ratio = contrast(rush.on_user_bubble, rush.user_bubble);
                assert!(ratio >= 4.5, "{look}: the user's words at {ratio:.2}");
                for ground in [rush.canvas, rush.item, rush.selection, rush.accent_surface] {
                    let ratio = contrast(rush.accent_text, ground);
                    assert!(ratio >= 4.5, "{look}: a link at {ratio:.2}");
                }

                let picked = if rush.is_dark {
                    accent.dark
                } else {
                    accent.light
                };
                if picked.s > 0.1 {
                    let turned = (rush.accent.h - picked.h).abs();
                    assert!(turned.min(1.0 - turned) < 0.03, "{look} turned {turned:.2}");
                    assert!(rush.accent.s > 0.4 * picked.s, "{look} went grey");
                }
            }
        }
    }

    // Failure case: with an orange or a red accent, a bot at work looks as if it waits or failed.
    #[test]
    fn custom_accent_preserves_semantic_dot_series_and_text_colors() {
        for plain in [RushTheme::light(), RushTheme::dark()] {
            let rush = plain.with_accent(offered(0xF7821B, 0xF7821B));
            for tone in [DotTone::Live, DotTone::Attention, DotTone::Ok, DotTone::Bad] {
                assert_eq!(tone.color(&rush), tone.color(&plain));
            }
            assert_eq!(rush.series, plain.series);
            assert_eq!(rush.text, plain.text);
        }
    }

    // Failure case: the app keeps indigo after the user picked a colour, or the picked one after
    // going back to Multicolor.
    #[cfg(feature = "visual-snapshot")]
    #[gpui::test]
    fn theme_applies_and_reverts_custom_accent_selection(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            let own = RushTheme::global(cx).accent;
            let apply = |accent, cx: &mut App| {
                let changed = wear(accent, cx);
                crate::theme::apply_appearance(RushTheme::global(cx).preference, None, cx);
                (changed, RushTheme::global(cx).accent)
            };
            let green = Some(offered(0x62BA46, 0x62BA46));
            let (changed, worn) = apply(green, cx);
            assert!(changed && worn != own);
            assert_eq!(apply(green, cx), (false, worn));
            assert_eq!(apply(None, cx), (true, own));
        });
    }
}
