//! Positioning helper for the Notion-style floating selection toolbar near the mouse cursor.

use gpui::{Bounds, Pixels, Point, point, px};

pub(super) const TOOLBAR_WIDTH: f32 = 248.0;
pub(super) const TOOLBAR_HEIGHT: f32 = 34.0;
const MARGIN: f32 = 12.0;
const GAP_ABOVE: f32 = 10.0;
const GAP_BELOW: f32 = 14.0;

/// Computes the top-left position of the floating selection toolbar relative to `container`.
/// Places it centered horizontally and just above `mouse`, flipping below if near the top edge.
pub(super) fn place_selection_toolbar(
    mouse: Point<Pixels>,
    container: Bounds<Pixels>,
) -> Point<Pixels> {
    let cw = f32::from(container.size.width);
    let ch = f32::from(container.size.height);
    let local_x = f32::from(mouse.x - container.origin.x);
    let local_y = f32::from(mouse.y - container.origin.y);

    let max_x = (cw - TOOLBAR_WIDTH - MARGIN).max(MARGIN);
    let x = (local_x - TOOLBAR_WIDTH / 2.0).clamp(MARGIN, max_x);

    let above_y = local_y - TOOLBAR_HEIGHT - GAP_ABOVE;
    let raw_y = if above_y >= MARGIN {
        above_y
    } else {
        local_y + GAP_BELOW
    };
    let max_y = (ch - TOOLBAR_HEIGHT - MARGIN).max(MARGIN);
    let y = raw_y.clamp(MARGIN, max_y);

    point(px(x), px(y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn places_above_cursor_and_clamps_to_container_edges() {
        let container = Bounds::new(point(px(100.0), px(80.0)), size(px(800.0), px(600.0)));

        // Centered in container: placed above cursor.
        let mid = place_selection_toolbar(point(px(500.0), px(380.0)), container);
        assert_eq!(
            mid,
            point(
                px(400.0 - TOOLBAR_WIDTH / 2.0),
                px(300.0 - TOOLBAR_HEIGHT - GAP_ABOVE)
            )
        );

        // Near left edge: clamped to MARGIN.
        let left = place_selection_toolbar(point(px(110.0), px(300.0)), container);
        assert_eq!(left.x, px(MARGIN));

        // Near right edge: clamped to container_width - TOOLBAR_WIDTH - MARGIN.
        let right = place_selection_toolbar(point(px(890.0), px(300.0)), container);
        assert_eq!(right.x, px(800.0 - TOOLBAR_WIDTH - MARGIN));

        // Near top edge: flips below cursor.
        let top = place_selection_toolbar(point(px(500.0), px(100.0)), container);
        assert_eq!(top.y, px(20.0 + GAP_BELOW));
    }
}
