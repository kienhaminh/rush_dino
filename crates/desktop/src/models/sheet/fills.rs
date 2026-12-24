//! The cells that formulas fill besides their own. No two formulas fill the same cell.

use std::collections::BTreeMap;

use super::place::{Area, Place};

#[derive(Debug, Clone, Default, PartialEq, Hash)]
pub(super) struct Fills {
    /// By the formula's cell, which is the first of them.
    areas: BTreeMap<Place, Area>,
    /// The same formulas by each column they fill, and there by the row they start at.
    columns: BTreeMap<usize, BTreeMap<usize, Place>>,
}

impl Fills {
    /// The formula at the first cell of `area` fills all of it.
    pub fn insert(&mut self, area: Area) {
        self.areas.insert(area.from, area);
        for col in area.cols() {
            let rows = self.columns.entry(col).or_default();
            rows.insert(area.from.row, area.from);
        }
    }

    /// What the formula at `place` fills.
    pub fn from(&self, place: Place) -> Option<Area> {
        self.areas.get(&place).copied()
    }

    /// The area that `place` is a part of.
    pub fn around(&self, place: Place) -> Option<Area> {
        self.meeting(Area::between(place, place)).next()
    }

    /// Those with cells in `area`.
    pub fn meeting(&self, area: Area) -> impl Iterator<Item = Area> {
        self.columns
            .range(area.cols())
            .flat_map(move |(col, rows)| {
                // Of those that start above it only the last can reach it.
                let above = rows.range(..area.from.row).next_back();
                let within = rows.range(area.rows());
                let found = above.into_iter().chain(within);
                let filled = found.map(|(_, from)| self.areas[from]);
                // Each one in the first column of it that is in `area`.
                filled.filter(move |filled| {
                    filled.meets(&area) && filled.from.col.max(area.from.col) == *col
                })
            })
    }

    /// All of them, from the top.
    pub fn iter(&self) -> impl Iterator<Item = Area> {
        self.areas.values().copied()
    }

    /// The rows and columns of a table of `size` with the cells filled.
    pub fn reach(&self, size: (usize, usize)) -> (usize, usize) {
        self.iter().fold(size, |size, area| {
            (size.0.max(area.to.row + 1), size.1.max(area.to.col + 1))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filled_cells_are_found_from_any_side() {
        let area = |a: (usize, usize), b: (usize, usize)| {
            Area::between(Place::new(a.0, a.1), Place::new(b.0, b.1))
        };
        let (tall, wide) = (area((1, 1), (5, 2)), area((7, 0), (7, 4)));
        let mut fills = Fills::default();
        fills.insert(tall);
        fills.insert(wide);
        for (looked_at, found) in [
            (area((0, 0), (9, 9)), vec![wide, tall]),
            (area((3, 2), (4, 9)), vec![tall]),
            (area((5, 1), (7, 1)), vec![tall, wide]),
            (area((6, 0), (6, 9)), vec![]),
            (area((0, 0), (6, 0)), vec![]),
            (area((7, 4), (9, 4)), vec![wide]),
        ] {
            let meeting: Vec<_> = fills.meeting(looked_at).collect();
            assert_eq!(meeting, found, "{looked_at:?}");
        }
        assert_eq!(fills.around(Place::new(5, 2)), Some(tall));
        assert_eq!(fills.around(Place::new(6, 2)), None);
        assert_eq!(fills.from(Place::new(7, 0)), Some(wide));
        assert_eq!(fills.reach((3, 9)), (8, 9));
    }
}
