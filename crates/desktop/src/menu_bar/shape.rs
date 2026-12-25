//! The outline of the panel: a sheet with an arrow that points at the icon, and how it unfolds
//! from a drop under the icon. The window is larger than the sheet, so that the arrow and the
//! shadow have room; all lengths count from the window's top left corner.

use gpui::{
    Bounds, BoxShadow, ContentMask, Hsla, IntoElement, PathBuilder, Pixels, Point, Size,
    Styled as _, Window, canvas, point, px, size,
};

/// Wide enough for a reply to read well, narrow enough to leave the work under it in sight.
pub const PANEL_WIDTH: Pixels = px(380.0);
/// The sheet turns around the chat box in step with the box's own corners.
pub(super) const SHEET_RADIUS: Pixels = px(26.0);
/// How far the arrow stands out of the sheet, and how wide it is where it leaves it.
pub(super) const ARROW: f32 = 10.0;
const ARROW_FOOT: Pixels = px(32.0);
/// Between the menu bar and the tip of the arrow.
const TIP_GAP: f32 = 2.0;
/// From the menu bar to the sheet.
pub(super) const DROPS_BY: Pixels = px(TIP_GAP + ARROW);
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
    /// The middle of the arrow.
    pub arrow: Pixels,
    /// How much of the sheet there is, and of what is on it: 0 none, 1 all.
    pub solid: f32,
    pub content: f32,
}

impl Outline {
    /// `open` is how far it has unfolded and `text` how much of its text shows, from 0 to 1.
    /// `arrow` counts from the sheet's left edge.
    pub(super) fn new((open, text): (f32, f32), height: Pixels, arrow: Pixels) -> Self {
        let open = open.clamp(0.0, 1.0);
        let whole = Bounds::new(sheet_origin(), size(PANEL_WIDTH, height));
        let reach = SHEET_RADIUS + ARROW_FOOT / 2.0;
        let arrow = whole.left() + arrow.clamp(reach, PANEL_WIDTH - reach);
        let between = |from: Pixels, to: Pixels| from + (to - from) * open;
        // It widens first and then drops, so that lines come into view whole.
        let wide = 1.0 - (1.0 - open).powi(2);
        let aside = |from: Pixels, to: Pixels| from + (to - from) * wide;
        let left = aside(arrow - DROP.width / 2.0, whole.left());
        let right = aside(arrow + DROP.width / 2.0, whole.right());
        let sheet = Bounds::new(
            point(left, whole.top()),
            size(right - left, between(DROP.height, height)),
        );
        Self {
            sheet,
            corners: between(DROP.height / 2.0, SHEET_RADIUS),
            arrow,
            // Long enough for a few frames, or the end of folding looks cut off.
            solid: (open / 0.5).min(1.0),
            content: text.clamp(0.0, 1.0),
        }
    }

    pub(super) fn tip(&self) -> Point<Pixels> {
        point(self.arrow, self.sheet.top() - px(ARROW))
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
        let tallest = past.into_iter().fold(now, |tallest, past| {
            if past.sheet.size.height > tallest.sheet.size.height {
                past
            } else {
                tallest
            }
        });
        Outline {
            arrow: now.arrow,
            ..tallest
        }
    }
}

/// The sheet and its arrow in one colour, for where the system has no glass to make them of. The
/// last of `shadows` rings the sheet, and `ring` goes on with that line around the arrow.
pub fn ground(
    outline: Outline,
    face: Hsla,
    ring: Hsla,
    shadows: Vec<BoxShadow>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |window_bounds, _, window, _| {
            let at = window_bounds.origin;
            let sheet = Bounds::new(outline.sheet.origin + at, outline.sheet.size);
            let corners = gpui::Corners::all(outline.corners);
            window.paint_drop_shadows(sheet, corners, &shadows);
            window.paint_quad(gpui::fill(sheet, face).corner_radii(corners));
            paint_arrow(outline.tip() + at, face, ring, window);
        },
    )
    .absolute()
    .size_full()
}

/// A point with hollow sides and a soft foot that covers the ring under it, as the glass has it.
fn paint_arrow(tip: Point<Pixels>, face: Hsla, ring: Hsla, window: &mut Window) {
    let half = f32::from(ARROW_FOOT) / 2.0;
    let arrow = |mut path: PathBuilder, lift: f32, closed: bool| {
        // From the middle of the arrow, and down from its tip.
        let at = |aside: f32, down: f32| point(tip.x + px(aside), tip.y + px(down + lift));
        path.move_to(at(-half, ARROW));
        path.cubic_bezier_to(at(-1.6, 0.7), at(-3.0, ARROW), at(-3.5, 1.5));
        path.curve_to(at(1.6, 0.7), at(0.0, -0.5));
        path.cubic_bezier_to(at(half, ARROW), at(3.5, 1.5), at(3.0, ARROW));
        if closed {
            path.close();
        }
        path.build()
    };
    if let Ok(path) = arrow(PathBuilder::fill(), 0.0, true) {
        window.paint_path(path, face);
    }
    // The ends of the foot lie on the sheet's own ring, which would show twice there.
    let rises = px(half * 0.72);
    let bounds = Bounds::from_corners(
        point(tip.x - rises, tip.y - px(1.0)),
        point(tip.x + rises, tip.y + px(ARROW)),
    );
    if let Ok(path) = arrow(PathBuilder::stroke(px(1.0)), -0.5, false) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            window.paint_path(path, ring);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TALL: Pixels = px(500.0);

    #[test]
    fn it_unfolds_from_a_drop_under_the_icon_to_the_whole_sheet() {
        let closed = Outline::new((0.0, 0.0), TALL, px(300.0));
        assert_eq!(closed.sheet.size, DROP);
        assert_eq!(closed.sheet.center().x, closed.arrow);
        assert_eq!((closed.solid, closed.content), (0.0, 0.0));

        let half = Outline::new((0.5, 0.3), TALL, px(300.0));
        let open = Outline::new((1.0, 1.0), TALL, px(300.0));
        assert_eq!(open.sheet.size, size(PANEL_WIDTH, TALL));
        assert_eq!(open.corners, SHEET_RADIUS);
        assert_eq!((open.solid, open.content), (1.0, 1.0));
        // Neither the arrow nor the sheet's top line moves on the way.
        for outline in [closed, half, open] {
            assert_eq!(outline.tip(), point(BESIDE + px(300.0), px(TIP_GAP)));
            assert!(outline.sheet.left() >= BESIDE);
            assert!(outline.sheet.right() <= BESIDE + PANEL_WIDTH);
        }
    }

    // Failure case: an icon in the corner of the display, with the arrow torn off the sheet.
    #[test]
    fn the_arrow_stays_off_the_round_corners() {
        for (at, stands) in [(px(-40.0), px(42.0)), (px(379.0), PANEL_WIDTH - px(42.0))] {
            assert_eq!(Outline::new((1.0, 1.0), TALL, at).arrow, BESIDE + stands);
        }
    }

    // Failure cases: the glass leaves the text behind when it shrinks, comes late when it grows,
    // or never gets where the sheet is.
    #[test]
    fn the_glass_waits_for_the_text_only_when_it_shrinks() {
        let sheet = |open: f32, arrow: f32| Outline::new((open, 1.0), TALL, px(arrow));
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
        let aside = trail.follow(sheet(0.1, 250.0));
        assert_eq!(aside.arrow, sheet(0.1, 250.0).arrow);
    }

    #[test]
    fn the_window_holds_the_arrow_and_the_shadow() {
        let window = window_size(TALL);
        let sheet = Outline::new((1.0, 1.0), TALL, px(190.0)).sheet;
        assert_eq!(window.width - sheet.right(), BESIDE);
        assert_eq!(window.height - sheet.bottom(), BELOW);
    }
}
