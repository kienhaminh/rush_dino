//! What data is drawn with: the colours of chart marks and the bar that shows a share. The hues
//! are macOS's own system colors, each deepened just as far as a mark needs to stand out from a
//! light page. States keep their own colours (`success`, `danger`): a mark says which series it
//! is, and no more.

use gpui::{
    Div, Hsla, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, v_flex};

use super::{RADIUS_PILL, RushTheme, TYPE_SECONDARY, TypeScale as _, hex};

/// macOS's system colors as chart marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marks {
    pub red: Hsla,
    pub orange: Hsla,
    pub green: Hsla,
    pub cyan: Hsla,
    pub purple: Hsla,
    pub pink: Hsla,
    /// Context: last week beside this one, "Other".
    pub gray: Hsla,
}

/// Two hues closer than this, in turns, look like one series.
const SAME_HUE: f32 = 0.07;

impl RushTheme {
    pub fn marks(&self) -> Marks {
        let [red, orange, green, cyan, purple, pink, gray] = if self.is_dark {
            [
                0xFF4245, 0xFF9230, 0x30D158, 0x3CD3FE, 0xDB34F2, 0xFF375F, 0x8E8E93,
            ]
        } else {
            [
                0xFF383C, 0xDB7922, 0x2CA74B, 0x009FC1, 0xCB30E0, 0xFF2D55, 0x8E8E93,
            ]
        }
        .map(hex);
        Marks {
            red,
            orange,
            green,
            cyan,
            purple,
            pink,
            gray,
        }
    }

    /// The colours of a chart's series, in order: the accent, then hues that stay apart from
    /// their neighbours for every kind of colour vision. A hue the accent already has is left
    /// out, whichever accent the Mac wears.
    pub fn series_marks(&self) -> Vec<Hsla> {
        let marks = self.marks();
        let near_accent = |color: &Hsla| {
            let apart = (color.h - self.accent.h).abs();
            self.accent.s > 0.2 && apart.min(1.0 - apart) < SAME_HUE
        };
        std::iter::once(self.accent)
            .chain(
                [
                    marks.orange,
                    marks.cyan,
                    marks.green,
                    marks.purple,
                    marks.pink,
                ]
                .into_iter()
                .filter(|color| !near_accent(color)),
            )
            .collect()
    }

    /// The colour of series `index`: past the last hue, everything is context.
    pub fn series_mark(&self, index: usize) -> Hsla {
        let marks = self.series_marks();
        marks.get(index).copied().unwrap_or(self.marks().gray)
    }

    /// The face of a group in a message (a note, a choice card, code): a tint and no line around
    /// it, as macOS tells a group from its window. It is see-through, so the group still stands
    /// out while the message under it is tinted by the pointer.
    pub fn inset(&self) -> Hsla {
        self.text.alpha(if self.is_dark { 0.055 } else { 0.045 })
    }

    /// Every other row of a table, as macOS alternates them: a tint, so it reads on whatever the
    /// table sits on.
    pub fn row_band(&self) -> Hsla {
        self.text.alpha(if self.is_dark { 0.05 } else { 0.035 })
    }
}

/// The round end of a chart's bar, away from the axis it stands on.
pub const BAR_CORNER: Pixels = px(4.0);

/// The area under a line, from `strength` of its colour along the line to next to nothing at the
/// foot of the plot.
#[allow(clippy::disallowed_methods)] // The one fill under a chart's line; charts take it from here.
pub fn under_line(color: Hsla, strength: f32) -> gpui::Background {
    gpui::linear_gradient(
        180.0,
        gpui::linear_color_stop(color.opacity(strength), 0.0),
        gpui::linear_color_stop(color.opacity(strength * 0.08), 1.0),
    )
}

/// How thick a [`share_bar`] is.
const SHARE_BAR: Pixels = px(6.0);

/// A share of a whole (0 to 1) as a bar that fills from its leading end, like a macOS progress
/// bar.
pub fn share_bar(share: f32, color: Hsla, rush: &RushTheme) -> Div {
    let share = share.clamp(0.0, 1.0);
    div()
        .w_full()
        .h(SHARE_BAR)
        .rounded(RADIUS_PILL)
        .bg(rush.tonal)
        .child(
            div()
                .h_full()
                .w(relative(share))
                // Its round ends need their own width, or a small share shows as a splinter.
                .when(share > 0.0, |bar| bar.min_w(SHARE_BAR))
                .rounded(RADIUS_PILL)
                .bg(color),
        )
}

/// A name on the left and its value on the right, over the control or bar that shows it.
pub fn named_value(
    name: impl Into<SharedString>,
    value: impl Into<SharedString>,
    under: impl IntoElement,
    rush: &RushTheme,
) -> Div {
    v_flex()
        .w_full()
        .gap_1p5()
        .type_size(TYPE_SECONDARY)
        .child(
            h_flex()
                .w_full()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rush.text)
                        .child(name.into()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .tabular_nums()
                        .text_color(rush.text_muted)
                        .child(value.into()),
                ),
        )
        .child(under)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::accent::{Accent, contrast};

    // Failure cases: a group melts into the message once the pointer tints it, or the quietest
    // text on it no longer reads.
    #[test]
    fn inset_surface_keeps_luminance_separation_and_subtle_text_contrast() {
        for rush in [RushTheme::light(), RushTheme::dark()] {
            for page in [rush.canvas, rush.canvas.blend(rush.message_hover())] {
                let face = page.blend(rush.inset());
                assert!((face.l - page.l).abs() >= 0.025, "{page:?} {face:?}");
                assert!(contrast(rush.text_subtle, face) >= 4.5, "{face:?}");
            }
        }
    }

    // Failure cases: a series drawn in the colour of the one beside it because the Mac wears that
    // accent, one too pale to see on the page, or a chart with more series than hues that starts over from the first.
    #[test]
    fn series_marks_stay_distinct_from_accent_and_meet_contrast_floor() {
        for base in [RushTheme::light(), RushTheme::dark()] {
            let marks = base.marks();
            for accent in [
                base.accent,
                marks.orange,
                marks.green,
                marks.cyan,
                marks.pink,
                marks.red,
            ] {
                let rush = base.with_accent(Accent {
                    light: accent,
                    dark: accent,
                });
                let series = rush.series_marks();
                assert!(series.len() >= 4, "{accent:?}: {}", series.len());
                for (ix, color) in series.iter().enumerate() {
                    for other in &series[ix + 1..] {
                        let apart = (color.h - other.h).abs();
                        let apart = apart.min(1.0 - apart);
                        assert!(apart >= 0.04, "{accent:?}: {color:?} and {other:?}");
                    }
                }
                for color in &series[1..] {
                    assert!(contrast(*color, rush.canvas) >= 3.0, "{color:?}");
                }
                assert_eq!(rush.series_mark(series.len()), rush.marks().gray);
                assert_eq!(rush.series_mark(40), rush.marks().gray);
            }
        }
    }
}
