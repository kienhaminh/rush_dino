//! What the formulas of a table give, for whoever reads its file as a text: pages, charts and
//! bots.

use super::formula::Fault;
use super::{Place, Results, Sheet, Value};

/// How many cells the formulas of a file may read before it is handed on as it is.
const READ_AT_MOST: usize = 10_000_000;

/// The file with its formulas worked out, or `None` when there is nothing to work out.
pub fn calculated(text: &str) -> Option<String> {
    let (sheet, results) = formulas(text)?;
    Some(sheet.write_calculated(&results))
}

/// What the formulas in the lines `from` to `to` of the file (from 1) give, one `E2 = 120` a line
/// and `most` bytes at most. `None` when there are none.
pub fn given(text: &str, from: usize, to: usize, most: usize) -> Option<String> {
    let (sheet, results) = formulas(text)?;
    let mut found: Vec<_> = results.iter().collect();
    found.sort_by_key(|(place, _)| *place);
    let mut lines = Vec::with_capacity(sheet.len());
    let mut next = 1;
    for row in &sheet.rows {
        let more = |text: &str| text.matches('\n').count();
        lines.push(next);
        next += 1 + row.line.as_deref().map_or(0, more);
    }
    // What a formula fills past the last line comes with that line.
    let last = lines.last().copied().unwrap_or(1);
    let line = |place: &Place| lines.get(place.row).copied().unwrap_or(last);
    let mut left = found
        .into_iter()
        .filter(|(place, _)| (from..=to).contains(&line(place)));
    let mut out = String::new();
    let mut said = 0;
    for (place, value) in left.by_ref() {
        let line = format!("{} = {}\n", place.name(), one_line(&value.show()));
        if out.len() + line.len() > most {
            said = 1;
            break;
        }
        out.push_str(&line);
    }
    let more = said + left.count();
    if more > 0 {
        out.push_str(&format!("[{more} more: read fewer lines at a time]\n"));
    }
    (!out.is_empty()).then_some(out)
}

fn formulas(text: &str) -> Option<(Sheet, Results)> {
    if !text.contains('=') {
        return None;
    }
    let (sheet, results) = worked_out(text, READ_AT_MOST)?;
    (!results.is_empty()).then_some((sheet, results))
}

/// The table in `text` with what its formulas give, or `None` when they read more than `most`
/// cells.
pub fn worked_out(text: &str, most: usize) -> Option<(Sheet, Results)> {
    let sheet = Sheet::read(text);
    let now = chrono::Local::now().naive_local();
    let mut results = sheet.calculate(now, most)?;
    // A text that starts with `=` and is no formula stays that text.
    results.retain(|value| *value != Value::Fault(Fault::Unread));
    Some((sheet, results))
}

fn one_line(text: &str) -> String {
    text.split(['\r', '\n']).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str =
        "Item,Price,Note\nDesk,120,\"two\nlines\"\nLamp,=B2/3,=====\nAll,=SUM(B2:B3),\n";

    #[test]
    fn calculated_writes_evaluated_formula_results_and_skips_plain_csv() {
        let read = "Item,Price,Note\nDesk,120,\"two\nlines\"\nLamp,40,=====\nAll,160,\n";
        assert_eq!(calculated(SHOP).as_deref(), Some(read));
        assert_eq!(calculated("a,b\n1,x=2\n"), None);
    }

    #[test]
    fn given_returns_formula_results_for_line_range_within_byte_limit() {
        assert_eq!(given(SHOP, 1, 5, 100).unwrap(), "B3 = 40\nB4 = 160\n");
        // The row of the lamp is the fourth line of the file.
        assert_eq!(given(SHOP, 4, 4, 100).unwrap(), "B3 = 40\n");
        assert_eq!(given(SHOP, 1, 3, 100), None);
        assert_eq!(
            given(SHOP, 1, 5, 10).unwrap(),
            "B3 = 40\n[1 more: read fewer lines at a time]\n"
        );
    }
}
