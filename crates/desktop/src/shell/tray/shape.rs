//! The panel unfolds from the menu bar icon. Coordinates include room for the shadow.

use gpui::{
    Bounds, BoxShadow, Hsla, IntoElement, Pixels, Point, Size, Styled as _, canvas, point, px, size,
};

/// Wide enough for a reply to read well, nanchor enough to leave the work under it in sight.
pub const PANEL_WIDTH: Pixels = px(380.0);
/// The sheet turns around the chat box in step with the box's own corners.
pub(super) const SHEET_RADIUS: Pixels = px(26.0);
/// Gap between the menu bar and the sheet.
pub(super) const DROPS_BY: Pixels = px(12.0);
/// Room for the shadow beside the sheet, and below it, where the light throws it.
const BESIDE: Pixels = px(36.0);
const BELOW: Pixels = px(52.0);
/// The drop that the panel unfolds from.
const DROP: Size<Pixels> = Size {
    width: px(44.0),
    height: px(20.0),
};

/// How large the window is for a sheet this tall.
pub fn window_size(height: Pixels) -> Size<Pixels> {
    size(PANEL_WIDTH + BESIDE * 2.0, DROPS_BY + height + BELOW)
}

/// Where the sheet starts in its window.
pub(super) fn sheet_origin() -> Point<Pixels> {
    point(BESIDE, DROPS_BY)
}

/// The panel as it is drawn now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline {
    pub sheet: Bounds<Pixels>,
    pub corners: Pixels,
    /// How much of the sheet there is, and of what is on it: 0 none, 1 all.
    pub solid: f32,
    pub content: f32,
}

impl Outline {
    /// `open` is how far it has unfolded and `text` how much of its text shows, from 0 to 1.
    /// `anchor` counts from the sheet's left edge.
    pub(super) fn new((open, text): (f32, f32), height: Pixels, anchor: Pixels) -> Self {
        let open = open.clamp(0.0, 1.0);
        let whole = Bounds::new(sheet_origin(), size(PANEL_WIDTH, height));
        let reach = DROP.width / 2.0;
        let anchor = whole.left() + anchor.clamp(reach, PANEL_WIDTH - reach);
        let between = |from: Pixels, to: Pixels| from + (to - from) * open;
        // It widens first and then drops, so that lines come into view whole.
        let wide = 1.0 - (1.0 - open).powi(2);
        let aside = |from: Pixels, to: Pixels| from + (to - from) * wide;
        let left = aside(anchor - DROP.width / 2.0, whole.left());
        let right = aside(anchor + DROP.width / 2.0, whole.right());
        let sheet = Bounds::new(
            point(left, whole.top()),
            size(right - left, between(DROP.height, height)),
        );
        Self {
            sheet,
            corners: between(DROP.height / 2.0, SHEET_RADIUS),
            // Long enough for a few frames, or the end of folding looks cut off.
            solid: (open / 0.5).min(1.0),
            content: text.clamp(0.0, 1.0),
        }
    }
}

/// The outlines of the last two frames. What gpui draws reaches the screen about that much later
/// than what AppKit is told, so a sheet of glass that shrinks waits for it: else the text would
/// stand beside the sheet.
pub(super) struct Trail([Outline; 2]);

impl Trail {
    pub fn new(outline: Outline) -> Self {
        Self([outline; 2])
    }

    /// The outline for the glass while `now` is drawn.
    pub fn follow(&mut self, now: Outline) -> Outline {
        let past = self.0;
        self.0 = [past[1], now];
        past.into_iter().fold(now, |tallest, past| {
            if past.sheet.size.height > tallest.sheet.size.height {
                past
            } else {
                tallest
            }
        })
    }
}

/// The rounded sheet on systems without glass.
pub fn ground(outline: Outline, face: Hsla, shadows: Vec<BoxShadow>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |window_bounds, _, window, _| {
            let at = window_bounds.origin;
            let sheet = Bounds::new(outline.sheet.origin + at, outline.sheet.size);
            let corners = gpui::Corners::all(outline.corners);
            window.paint_drop_shadows(sheet, corners, &shadows);
            window.paint_quad(gpui::fill(sheet, face).corner_radii(corners));
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TALL: Pixels = px(500.0);

    #[test]
    fn outline_interpolates_clamps_edges_and_reserves_window_margins() {
        let closed = Outline::new((0.0, 0.0), TALL, px(300.0));
        assert_eq!(closed.sheet.size, DROP);
        assert_eq!(closed.sheet.center().x, BESIDE + px(300.0));
        assert_eq!((closed.solid, closed.content), (0.0, 0.0));

        let half = Outline::new((0.5, 0.3), TALL, px(300.0));
        let open = Outline::new((1.0, 1.0), TALL, px(300.0));
        assert_eq!(open.sheet.size, size(PANEL_WIDTH, TALL));
        assert_eq!(open.corners, SHEET_RADIUS);
        assert_eq!((open.solid, open.content), (1.0, 1.0));
        // The sheet's top edge stays fixed on the way.
        for outline in [closed, half, open] {
            assert_eq!(outline.sheet.top(), DROPS_BY);
            assert!(outline.sheet.left() >= BESIDE);
            assert!(outline.sheet.right() <= BESIDE + PANEL_WIDTH);
        }

        // Clamps folded drop inside sheet at edges; open outline is anchor-independent.
        for x in [-40.0, 379.0] {
            let folded = Outline::new((0.0, 0.0), TALL, px(x));
            assert!(folded.sheet.left() >= BESIDE);
            assert!(folded.sheet.right() <= BESIDE + PANEL_WIDTH);
            assert_eq!(
                Outline::new((1.0, 1.0), TALL, px(x)),
                Outline::new((1.0, 1.0), TALL, px(190.0))
            );
        }

        // Window size reserves horizontal and bottom margins around sheet.
        assert_eq!(
            SHEET_RADIUS,
            crate::theme::RADIUS_CAPSULE + super::super::panel::ROW_SIDE
        );
        let window = window_size(TALL);
        let sheet = Outline::new((1.0, 1.0), TALL, px(190.0)).sheet;
        assert_eq!(window.width - sheet.right(), BESIDE);
        assert_eq!(window.height - sheet.bottom(), BELOW);
    }

    // Failure cases: the glass leaves the text behind when it shrinks, comes late when it grows,
    // or never gets where the sheet is.
    #[test]
    fn trail_delays_glass_outline_only_while_shrinking() {
        let sheet = |open: f32, anchor: f32| Outline::new((open, 1.0), TALL, px(anchor));
        let mut trail = Trail::new(sheet(0.0, 190.0));
        for (now, glass) in [
            (0.4, 0.4),
            (0.6, 0.6),
            (0.5, 0.6),
            (0.3, 0.6),
            (0.1, 0.5),
            (0.1, 0.3),
            (0.1, 0.1),
        ] {
            assert_eq!(trail.follow(sheet(now, 190.0)), sheet(glass, 190.0));
        }
    }
}
