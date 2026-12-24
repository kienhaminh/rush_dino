//! Where a cell is: rows and columns counted from 0, written the way every spreadsheet writes
//! them (`B2`, `B2:D9`).

/// The most rows and columns a table has anywhere.
pub const MOST_ROWS: usize = 1_048_576;
pub const MOST_COLUMNS: usize = 16_384;

/// One cell of a table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    pub row: usize,
    pub col: usize,
}

impl Place {
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }

    /// `B2`
    pub fn name(self) -> String {
        format!("{}{}", column_name(self.col), self.row + 1)
    }
}

/// Cells between two corners, both among them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Area {
    pub from: Place,
    pub to: Place,
}

impl Area {
    /// The area two opposite corners span, whichever they are.
    pub fn between(a: Place, b: Place) -> Self {
        Self {
            from: Place::new(a.row.min(b.row), a.col.min(b.col)),
            to: Place::new(a.row.max(b.row), a.col.max(b.col)),
        }
    }

    pub fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.from.row..=self.to.row
    }

    pub fn cols(&self) -> std::ops::RangeInclusive<usize> {
        self.from.col..=self.to.col
    }

    pub fn height(&self) -> usize {
        self.to.row - self.from.row + 1
    }

    pub fn width(&self) -> usize {
        self.to.col - self.from.col + 1
    }

    pub fn is_one(&self) -> bool {
        self.from == self.to
    }

    pub fn holds(&self, place: Place) -> bool {
        self.rows().contains(&place.row) && self.cols().contains(&place.col)
    }

    /// Whether some cells are in both.
    pub fn meets(&self, other: &Self) -> bool {
        let meet = |a: std::ops::RangeInclusive<usize>, b: std::ops::RangeInclusive<usize>| {
            a.start() <= b.end() && b.start() <= a.end()
        };
        meet(self.rows(), other.rows()) && meet(self.cols(), other.cols())
    }

    /// The area with `place` in it too.
    pub fn with(self, place: Place) -> Self {
        let low = Area::between(self.from, place).from;
        Self {
            from: low,
            to: Area::between(self.to, place).to,
        }
    }

    /// Row by row.
    pub fn places(self) -> impl Iterator<Item = Place> {
        self.rows()
            .flat_map(move |row| self.cols().map(move |col| Place::new(row, col)))
    }

    /// `B2:D9`, or `B2` for one cell.
    pub fn name(&self) -> String {
        if self.is_one() {
            self.from.name()
        } else {
            format!("{}:{}", self.from.name(), self.to.name())
        }
    }
}

/// Cells in some rows, top to bottom, that need not be next to each other: others may be hidden
/// between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub rows: Vec<usize>,
    pub cols: std::ops::RangeInclusive<usize>,
}

impl Block {
    /// Row by row.
    pub fn places(&self) -> impl Iterator<Item = Place> {
        self.rows
            .iter()
            .flat_map(|row| self.cols.clone().map(|col| Place::new(*row, col)))
    }

    pub fn is_one(&self) -> bool {
        self.rows.len() == 1 && self.cols.start() == self.cols.end()
    }

    pub fn holds(&self, place: Place) -> bool {
        self.cols.contains(&place.col) && self.rows.binary_search(&place.row).is_ok()
    }
}

impl From<Area> for Block {
    fn from(area: Area) -> Self {
        Self {
            rows: area.rows().collect(),
            cols: area.cols(),
        }
    }
}

/// The letters over a column: `A` to `Z`, then `AA`.
pub fn column_name(mut col: usize) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(b'A' + (col % 26) as u8);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    letters.iter().rev().map(|b| char::from(*b)).collect()
}

/// The column under `letters`, in either case. Three letters are the most a column has.
pub fn column_of(letters: &str) -> Option<usize> {
    if letters.is_empty() || letters.len() > 3 || !letters.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return None;
    }
    let count = letters.bytes().fold(0, |sum, b| {
        sum * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1
    });
    Some(count - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_in_letters() {
        for (col, name) in [
            (0, "A"),
            (25, "Z"),
            (26, "AA"),
            (51, "AZ"),
            (701, "ZZ"),
            (702, "AAA"),
        ] {
            assert_eq!(column_name(col), name);
            assert_eq!(column_of(name), Some(col));
        }
        assert_eq!(column_of("b"), Some(1));
        assert_eq!(column_of(""), None);
        assert_eq!(column_of("ABCD"), None);
        assert_eq!(column_of("A1"), None);
    }

    #[test]
    fn an_area_is_the_same_from_any_corner() {
        let area = Area::between(Place::new(8, 1), Place::new(1, 3));
        assert_eq!(area.name(), "B2:D9");
        assert_eq!((area.height(), area.width()), (8, 3));
        assert!(area.holds(Place::new(4, 2)) && !area.holds(Place::new(4, 0)));
        assert_eq!(
            Area::between(Place::new(0, 0), Place::new(0, 0)).name(),
            "A1"
        );
    }
}
