//! Where the cells of a table are on its page: the letters over its columns and its first row
//! hold still while the others scroll under them.

use std::rc::Rc;

use gpui::{Bounds, Pixels, Point, Size, point, px, size};

use crate::models::sheet::{Area, Place};

pub(super) const ROW: f32 = 28.0;
/// The room of the letters over the columns.
pub(super) const LETTERS: f32 = 24.0;
/// The room of the numbers beside the rows, for up to three digits and for each one more.
const NUMBERS: f32 = 40.0;
const DIGIT: f32 = 8.0;
/// How near a column's edge the pointer takes hold of it.
const GRIP: f32 = 4.0;

/// The rows on the page from the top. The one that names the columns is always the first.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Lines {
    pub header: bool,
    /// How many rows there are, with the empty ones past the end.
    pub count: usize,
    /// The rows under the names that are shown, when some are hidden.
    pub only: Option<Rc<Vec<usize>>>,
}

impl Lines {
    pub fn len(&self) -> usize {
        match &self.only {
            Some(rows) => rows.len() + self.still(),
            None => self.count,
        }
    }

    /// How many hold still.
    pub fn still(&self) -> usize {
        usize::from(self.header && self.count > 0)
    }

    /// The row at the line `at`.
    pub fn row(&self, at: usize) -> Option<usize> {
        match &self.only {
            Some(rows) if at >= self.still() => rows.get(at - self.still()).copied(),
            _ => (at < self.count).then_some(at),
        }
    }

    /// The line of `row`, or of the next one that is shown.
    pub fn line(&self, row: usize) -> usize {
        match &self.only {
            Some(rows) if row >= self.still() => {
                self.still() + rows.partition_point(|shown| *shown < row)
            }
            _ => row,
        }
    }

    pub fn shows(&self, row: usize) -> bool {
        self.row(self.line(row)) == Some(row)
    }

    /// The rows from `from` to `to` that are shown.
    pub fn rows(&self, from: usize, to: usize) -> Vec<usize> {
        (self.line(from)..self.len())
            .map_while(|at| self.row(at))
            .take_while(|row| *row <= to)
            .collect()
    }
}

/// What is under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Spot {
    /// Where the letters and the numbers meet.
    Corner,
    Letter(usize),
    /// The right edge of a column, between the letters.
    Edge(usize),
    Number(usize),
    Cell(Place),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Layout {
    pub lines: Lines,
    /// Where each column starts, counted from the first one, and where the last one ends.
    pub starts: Vec<f32>,
    /// How far the cells are scrolled, to the right and down.
    pub scrolled: (f32, f32),
    pub view: (f32, f32),
}

impl Layout {
    pub fn cols(&self) -> usize {
        self.starts.len() - 1
    }

    /// The room beside the rows for their numbers.
    pub fn gutter(&self) -> f32 {
        let digits = self.lines.count.max(1).ilog10() as f32 + 1.0;
        NUMBERS + (digits - 3.0).max(0.0) * DIGIT
    }

    /// Where the rows that scroll start.
    pub fn top(&self) -> f32 {
        LETTERS + self.lines.still() as f32 * ROW
    }

    /// All there is to scroll, with what holds still.
    pub fn whole(&self) -> Size<Pixels> {
        let rows = self.lines.len() - self.lines.still();
        size(
            px(self.gutter() + self.starts[self.cols()]),
            px(self.top() + rows as f32 * ROW),
        )
    }

    /// `at` is under the last row, where a filter leaves the page empty.
    pub fn is_past(&self, at: Point<Pixels>) -> bool {
        f32::from(at.y) >= self.bottom()
    }

    /// Where the last row ends.
    pub fn bottom(&self) -> f32 {
        self.top_of(self.lines.len())
    }

    fn left_of(&self, col: usize) -> f32 {
        self.gutter() + self.starts[col.min(self.cols())] - self.scrolled.0
    }

    fn top_of(&self, line: usize) -> f32 {
        if line < self.lines.still() {
            return LETTERS + line as f32 * ROW;
        }
        self.top() + (line - self.lines.still()) as f32 * ROW - self.scrolled.1
    }

    /// The columns with any part on the page.
    pub fn cols_shown(&self) -> std::ops::Range<usize> {
        let from = self.starts.partition_point(|x| *x <= self.scrolled.0);
        let end = self.scrolled.0 + self.view.0 - self.gutter();
        let to = self.starts.partition_point(|x| *x < end);
        from.saturating_sub(1)..to.min(self.cols())
    }

    /// The lines with any part on the page, of those that scroll.
    pub fn lines_shown(&self) -> std::ops::Range<usize> {
        let still = self.lines.still();
        let from = (self.scrolled.1 / ROW) as usize;
        let count = ((self.view.1 - self.top()).max(0.0) / ROW).ceil() as usize + 1;
        (still + from).min(self.lines.len())..(still + from + count).min(self.lines.len())
    }

    /// Where the cells of `area` are, counted from the corner of the page. Rows that are hidden
    /// take no room.
    pub fn bounds(&self, area: Area) -> Bounds<Pixels> {
        let (left, right) = (self.left_of(area.from.col), self.left_of(area.to.col + 1));
        let from = self.lines.line(area.from.row);
        let past = self.lines.line(area.to.row + 1).max(from);
        // An area from the still row on goes on under it.
        let top = self.top_of(from);
        let bottom = if past > from {
            self.top_of(past - 1) + ROW
        } else {
            top
        };
        Bounds::from_corners(
            point(px(left), px(top)),
            point(px(right), px(bottom.max(top))),
        )
    }

    pub fn spot(&self, at: Point<Pixels>) -> Spot {
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let along = x - self.gutter() + self.scrolled.0;
        let col = self
            .starts
            .partition_point(|start| *start <= along)
            .clamp(1, self.cols().max(1))
            - 1;
        let line = if y < self.top() {
            ((y - LETTERS) / ROW).max(0.0) as usize
        } else {
            self.lines.still() + ((y - self.top() + self.scrolled.1) / ROW) as usize
        };
        let last = self.lines.len().saturating_sub(1);
        let row = self.lines.row(line.min(last)).unwrap_or(0);
        match (x < self.gutter(), y < LETTERS) {
            (true, true) => Spot::Corner,
            (true, false) => Spot::Number(row),
            (false, true) => {
                if along - self.starts[col] < GRIP && col > 0 {
                    Spot::Edge(col - 1)
                } else if self.starts[col + 1] - along < GRIP {
                    Spot::Edge(col)
                } else {
                    Spot::Letter(col)
                }
            }
            (false, false) => Spot::Cell(Place::new(row, col)),
        }
    }

    /// How far to scroll so that `place` is in full view, over the lowest `clear` of the page.
    pub fn scrolled_to(&self, place: Place, clear: f32) -> (f32, f32) {
        let (mut x, mut y) = self.scrolled;
        let col = place.col.min(self.cols() - 1);
        let wide = self.view.0 - self.gutter();
        x = x
            .max(self.starts[col + 1] - wide)
            .min(self.starts[col])
            .max(0.0);
        let line = self.lines.line(place.row);
        if line >= self.lines.still() {
            let top = (line - self.lines.still()) as f32 * ROW;
            let tall = (self.view.1 - self.top() - clear).max(ROW);
            y = y.max(top + ROW - tall).min(top).max(0.0);
        }
        (x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(only: Option<Vec<usize>>) -> Layout {
        Layout {
            lines: Lines {
                header: true,
                count: 100,
                only: only.map(Rc::new),
            },
            starts: vec![0.0, 100.0, 180.0, 300.0],
            scrolled: (0.0, 0.0),
            view: (300.0, 200.0),
        }
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn layout_spot_hit_tests_headers_edges_scrolled_cells_and_bounds() {
        let mut layout = layout(None);
        assert_eq!(layout.spot(at(10.0, 10.0)), Spot::Corner);
        assert_eq!(layout.spot(at(90.0, 10.0)), Spot::Letter(0));
        assert_eq!(layout.spot(at(138.0, 10.0)), Spot::Edge(0));
        assert_eq!(layout.spot(at(142.0, 10.0)), Spot::Edge(0));
        assert_eq!(layout.spot(at(10.0, 90.0)), Spot::Number(2));
        assert_eq!(layout.spot(at(150.0, 60.0)), Spot::Cell(Place::new(1, 1)));
        layout.scrolled = (100.0, 280.0);
        assert_eq!(layout.spot(at(50.0, 30.0)), Spot::Cell(Place::new(0, 1)));
        assert_eq!(layout.spot(at(50.0, 60.0)), Spot::Cell(Place::new(11, 1)));
        // Past the end is the last there is.
        assert_eq!(
            layout.spot(at(9000.0, 9000.0)),
            Spot::Cell(Place::new(99, 2))
        );
    }

    #[test]
    fn hidden_rows_take_no_room() {
        let layout = layout(Some(vec![3, 7, 8]));
        assert_eq!(layout.lines.len(), 4);
        assert_eq!(layout.spot(at(50.0, 90.0)), Spot::Cell(Place::new(7, 0)));
        assert!(!layout.is_past(at(50.0, 135.0)) && layout.is_past(at(50.0, 137.0)));
        assert_eq!(layout.lines.rows(1, 7), [3, 7]);
        assert_eq!(layout.lines.rows(0, 99), [0, 3, 7, 8]);
        assert!(layout.lines.shows(0) && !layout.lines.shows(4));
        let area = Area::between(Place::new(4, 0), Place::new(8, 0));
        assert_eq!(layout.bounds(area).size.height, px(2.0 * ROW));
        let hidden = Area::between(Place::new(4, 0), Place::new(5, 0));
        assert_eq!(layout.bounds(hidden).size.height, px(0.0));
    }

    #[test]
    fn layout_scrolled_to_reveals_offscreen_cell_and_preserves_visible_cell() {
        let mut layout = layout(None);
        assert_eq!(layout.scrolled_to(Place::new(2, 0), 0.0), (0.0, 0.0));
        assert_eq!(layout.scrolled_to(Place::new(9, 2), 0.0), (40.0, 104.0));
        layout.scrolled = (180.0, 1000.0);
        assert_eq!(layout.scrolled_to(Place::new(0, 0), 0.0), (0.0, 1000.0));
        assert_eq!(layout.scrolled_to(Place::new(1, 2), 0.0), (180.0, 0.0));
    }
}
