//! A formula worked out cell by cell, as `SUMPRODUCT((B2:B9="Food")*C2:C9)` asks for.

use super::calc::{Value, Work};
use super::formula::{Cells, Expr, Fault, Reference};
use super::place::{Area, Place};

/// What an expression gives for each of the cells it names, row by row.
pub(super) struct Spread {
    pub size: (usize, usize),
    pub values: Vec<Value>,
}

impl Spread {
    pub fn one(value: Value) -> Self {
        Self {
            size: (1, 1),
            values: vec![value],
        }
    }
}

impl Work<'_> {
    /// What `expr` gives for each cell of the areas in it. `None` when it is about one value.
    pub(super) fn spread(&self, expr: &Expr) -> Option<Spread> {
        let mut areas = Vec::new();
        self.areas(expr, &mut areas);
        let height = areas.iter().map(Area::height).max()?;
        let width = areas.iter().map(Area::width).max()?;
        // One row or one column goes with every other.
        let fits = |area: &Area| {
            [1, height].contains(&area.height()) && [1, width].contains(&area.width())
        };
        if !areas.iter().all(fits) {
            return Some(Spread::one(Value::Fault(Fault::Value)));
        }
        let places = (0..height).flat_map(|row| (0..width).map(move |col| (row, col)));
        Some(Spread {
            size: (height, width),
            values: match expr {
                Expr::Cells(cells) => self
                    .part(cells)
                    .places()
                    .map(|place| self.cell(place).clone())
                    .collect(),
                _ => places.map(|at| self.value(&self.at(expr, at))).collect(),
            },
        })
    }

    /// The areas in `expr` that stand where one value belongs.
    fn areas(&self, expr: &Expr, found: &mut Vec<Area>) {
        match expr {
            Expr::Cells(Cells::One(_)) => {}
            Expr::Cells(cells) => found.push(self.part(cells)),
            Expr::Negate(inner) | Expr::Percent(inner) => self.areas(inner, found),
            Expr::Operate(_, a, b) => {
                self.areas(a, found);
                self.areas(b, found);
            }
            Expr::Call(function, arguments) => {
                for (ix, argument) in arguments.iter().enumerate() {
                    if !function.takes_cells(ix) {
                        self.areas(argument, found);
                    }
                }
            }
            _ => {}
        }
    }

    /// `cells` down to the last row of the table.
    fn part(&self, cells: &Cells) -> Area {
        self.area(cells).unwrap_or_else(|| {
            let from = cells.area(1).from;
            Area::between(from, from)
        })
    }

    /// `expr` for the cell `row` and `col` into its areas.
    fn at(&self, expr: &Expr, at: (usize, usize)) -> Expr {
        let inner = |expr: &Expr| Box::new(self.at(expr, at));
        match expr {
            Expr::Cells(cells) if !matches!(cells, Cells::One(_)) => {
                let area = self.part(cells);
                let row = area.from.row + at.0.min(area.height() - 1);
                let col = area.from.col + at.1.min(area.width() - 1);
                Expr::Cells(Cells::One(Reference {
                    place: Place::new(row, col),
                    fixed_row: false,
                    fixed_col: false,
                }))
            }
            Expr::Negate(of) => Expr::Negate(inner(of)),
            Expr::Percent(of) => Expr::Percent(inner(of)),
            Expr::Operate(operator, a, b) => Expr::Operate(*operator, inner(a), inner(b)),
            Expr::Call(function, arguments) => {
                let arguments = arguments.iter().enumerate();
                let arguments = arguments.map(|(ix, argument)| match function.takes_cells(ix) {
                    true => argument.clone(),
                    false => self.at(argument, at),
                });
                Expr::Call(*function, arguments.collect())
            }
            other => other.clone(),
        }
    }
}
