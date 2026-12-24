//! A sheet's formulas, with one filled down a column written once.

/// A formula and the cell it is in, both counted from 1.
#[derive(Debug, Clone)]
pub(super) struct Formula {
    pub row: u32,
    pub column: u32,
    /// The cells it was filled into, where the file says so.
    pub area: Option<String>,
    pub text: String,
}

/// The formulas by the cells they are in, such as `E2:E9`, with the text of the first.
pub(super) fn groups(formulas: Vec<Formula>) -> Vec<(String, String)> {
    let mut found: Vec<((u32, u32), String, String)> = Vec::new();
    let mut alone = Vec::new();
    for formula in formulas {
        match formula.area {
            Some(area) => found.push(((formula.row, formula.column), area, formula.text)),
            None => alone.push((relative(&formula), formula)),
        }
    }
    // Down the columns first, then what is left along the rows.
    alone.sort_by_key(|(_, formula)| (formula.column, formula.row));
    let runs = |formulas: Vec<(String, Formula)>, down: bool| {
        let next = move |a: &(String, Formula), b: &(String, Formula)| {
            let step = if down {
                (a.1.row + 1, a.1.column)
            } else {
                (a.1.row, a.1.column + 1)
            };
            a.0 == b.0 && step == (b.1.row, b.1.column)
        };
        let runs = formulas.chunk_by(next).map(<[_]>::to_vec);
        runs.collect::<Vec<_>>()
    };
    let (filled, mut single): (Vec<_>, Vec<_>) =
        runs(alone, true).into_iter().partition(|run| run.len() > 1);
    single.sort_by_key(|run| (run[0].1.row, run[0].1.column));
    let along = runs(single.into_iter().flatten().collect(), false);
    for run in filled.into_iter().chain(along) {
        let (first, last) = (&run[0].1, &run[run.len() - 1].1);
        let mut cells = format!("{}{}", letters(first.column), first.row);
        if run.len() > 1 {
            cells.push_str(&format!(":{}{}", letters(last.column), last.row));
        }
        found.push(((first.row, first.column), cells, first.text.clone()));
    }
    found.sort_by_key(|(at, ..)| *at);
    let found = found.into_iter().map(|(_, cells, text)| (cells, text));
    found.collect()
}

/// The formula with every cell it names written as how far that is, so that one filled into
/// other cells is the same there.
fn relative(formula: &Formula) -> String {
    let text = formula.text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    let mut quote = None;
    while at < text.len() {
        let byte = text[at];
        match quote {
            Some(open) if byte == open => quote = None,
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            _ => {}
        }
        let begins = at == 0 || !is_word(text[at - 1]);
        if quote.is_none() && begins {
            if let Some((length, name)) = named(&formula.text[at..], formula) {
                out.push_str(&name);
                at += length;
                continue;
            }
        }
        let letter = formula.text[at..].chars().next().unwrap_or(' ');
        out.push(letter);
        at += letter.len_utf8();
    }
    out
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$') || !byte.is_ascii()
}

/// The cell that `text` begins with, as its distance from the formula, and the length of its name.
fn named(text: &str, from: &Formula) -> Option<(usize, String)> {
    let end = text
        .bytes()
        .position(|byte| !is_word(byte))
        .unwrap_or(text.len());
    // LOG10( is a function.
    if text.as_bytes().get(end) == Some(&b'(') {
        return None;
    }
    let name = text.get(..end)?;
    let (fixed_column, rest) = match name.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, name),
    };
    let split = rest.find(|letter: char| !letter.is_ascii_alphabetic())?;
    let (column, rest) = rest.split_at(split);
    let (fixed_row, row) = match rest.strip_prefix('$') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let (row, column) = place(&format!("{column}{row}"))?;
    let part = |fixed: bool, to: u32, from: u32| match fixed {
        true => format!("={to}"),
        false => format!("{:+}", i64::from(to) - i64::from(from)),
    };
    let row = part(fixed_row, row, from.row);
    let column = part(fixed_column, column, from.column);
    Some((end, format!("{{{row},{column}}}")))
}

/// The row and column of a cell by its name.
pub(super) fn place(name: &str) -> Option<(u32, u32)> {
    let split = name.find(|letter: char| letter.is_ascii_digit())?;
    let (letters, digits) = name.split_at(split);
    if !(1..=3).contains(&letters.len()) || !letters.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let column = letters.bytes().fold(0, |column, letter| {
        column * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1
    });
    let row = digits
        .parse()
        .ok()
        .filter(|row| (1..=1_048_576).contains(row))?;
    Some((row, column))
}

/// The name of a column, from A.
pub(super) fn letters(mut column: u32) -> String {
    let mut name = Vec::new();
    while column > 0 {
        name.push(b'A' + ((column - 1) % 26) as u8);
        column = (column - 1) / 26;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formula(cell: &str, text: &str) -> Formula {
        let (row, column) = place(cell).unwrap();
        Formula {
            row,
            column,
            area: None,
            text: text.into(),
        }
    }

    // Failure cases: a thousand rows with one formula take a thousand lines, or two different
    // formulas under each other are taken for one.
    #[test]
    fn a_formula_filled_down_or_across_is_written_once() {
        let found = groups(vec![
            formula("E2", "C2*D2*$H$1"),
            formula("E3", "C3*D3*$H$1"),
            formula("E4", "C4*D4*$H$1"),
            formula("E5", "C5*D4*$H$1"),
            formula("C9", "SUM(C2:C8)"),
            formula("D9", "SUM(D2:D8)"),
            formula("E9", "SUM(E2:E8)"),
            formula("F2", "LOG10(E2)&\"C2\"&'Năm C2'!A1"),
            formula("F3", "LOG10(E3)&\"C2\"&'Năm C2'!A2"),
            Formula {
                area: Some("G2:G9".into()),
                ..formula("G2", "E2/2")
            },
        ]);
        let found: Vec<_> = found
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("E2:E4", "C2*D2*$H$1"),
                ("F2:F3", "LOG10(E2)&\"C2\"&'Năm C2'!A1"),
                ("G2:G9", "E2/2"),
                ("E5", "C5*D4*$H$1"),
                ("C9:E9", "SUM(C2:C8)"),
            ]
        );
    }

    #[test]
    fn columns_are_named_as_in_excel() {
        for (name, at) in [
            ("A1", (1, 1)),
            ("Z9", (9, 26)),
            ("AA10", (10, 27)),
            ("XFD1048576", (1_048_576, 16_384)),
        ] {
            assert_eq!(place(name), Some(at));
            assert_eq!(format!("{}{}", letters(at.1), at.0), name);
        }
        assert_eq!(place("A0"), None);
        assert_eq!(place("TEXT1"), None);
    }
}
