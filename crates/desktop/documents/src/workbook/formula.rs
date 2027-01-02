//! Formula tokenizer for grouping shared formulas when reading a workbook.

use std::ops::Range;

use super::formulas::place;

/// Excel's maximum function arguments.
pub(super) const MOST_ARGUMENTS: usize = 255;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token<'a> {
    Number,
    Text,
    Fault,
    /// `{1,2;3,4}`
    Array,
    Cells(Cells<'a>),
    /// A function, up to its bracket.
    Function,
    /// A name someone gave to cells or to a value.
    Name,
    /// Cells of a table by the names of its columns, or of another file.
    Elsewhere,
    Sign,
}

/// Cells a formula names, such as `Bảng!$A$1:B9`, `A:C` or `2:4`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Cells<'a> {
    /// The sheet as it is written, with its quotes.
    pub sheet: Option<&'a str>,
    pub from: Corner,
    pub to: Option<Corner>,
}

/// A half without a number is a whole row or column. The second of each says whether it holds
/// still when the formula is moved.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Corner {
    pub row: Option<(u32, bool)>,
    pub column: Option<(u32, bool)>,
}

impl Corner {
    /// The corner `text` begins with, and how long it is.
    fn read(text: &str) -> Option<(Self, usize)> {
        let end = text
            .find(|letter: char| !is_word(letter))
            .unwrap_or(text.len());
        let name = &text[..end];
        let (fixed_column, rest) = match name.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, name),
        };
        let split = rest.find(|letter: char| !letter.is_ascii_alphabetic());
        let (column, rest) = rest.split_at(split.unwrap_or(rest.len()));
        if rest.is_empty() {
            let (_, column) = place(&format!("{column}1"))?;
            let column = Some((column, fixed_column));
            return Some((Self { row: None, column }, end));
        }
        let (fixed_row, row) = match rest.strip_prefix('$') {
            Some(rest) if !column.is_empty() => (true, rest),
            _ => (fixed_column && column.is_empty(), rest),
        };
        if column.is_empty() {
            let (row, _) = place(&format!("A{row}"))?;
            let row = Some((row, fixed_row));
            return Some((Self { row, column: None }, end));
        }
        let (row, column) = place(&format!("{column}{row}"))?;
        let corner = Self {
            row: Some((row, fixed_row)),
            column: Some((column, fixed_column)),
        };
        Some((corner, end))
    }
}

fn is_word(letter: char) -> bool {
    letter.is_alphanumeric() || matches!(letter, '_' | '.' | '$' | '\\' | '?')
}

/// The formula piece by piece, each with where it is. `None` when it holds what no formula does.
pub(super) fn tokens(formula: &str) -> Option<Vec<(Token<'_>, Range<usize>)>> {
    const SIGNS: [&str; 18] = [
        "<=", ">=", "<>", "+", "-", "*", "/", "^", "&", "=", "<", ">", "(", ")", ",", ";", "%", ":",
    ];
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(first) = formula[at..].chars().next() {
        let rest = &formula[at..];
        if first.is_whitespace() {
            at += first.len_utf8();
            continue;
        }
        let sign = SIGNS.iter().find(|sign| rest.starts_with(**sign));
        let (token, long) = if let Some(sign) = sign {
            (Token::Sign, sign.len())
        } else if matches!(first, '@' | '#') && !starts_fault(rest) {
            (Token::Sign, 1)
        } else if first == '"' {
            (Token::Text, quoted(rest, '"')?)
        } else if first == '#' {
            (Token::Fault, starts_fault(rest).then(|| fault_len(rest))?)
        } else if first == '{' {
            (Token::Array, array_len(rest)?)
        } else if let Some(cells) = cells(rest) {
            cells
        } else if first.is_ascii_digit() || first == '.' {
            (Token::Number, number_len(rest)?)
        } else if first == '[' {
            let end = bracket_len(rest)?;
            let is_file = rest[end..].starts_with(|letter| is_word(letter) || letter == '!');
            if is_file {
                let end = rest.find('!')? + 1;
                let end = end + cells(&rest[end..]).map_or(0, |(_, long)| long);
                (Token::Elsewhere, end)
            } else {
                (Token::Elsewhere, end)
            }
        } else if is_word(first) {
            let end = rest
                .find(|letter: char| !is_word(letter))
                .unwrap_or(rest.len());
            match rest[end..].chars().next() {
                Some('(') => (Token::Function, end + 1),
                Some('[') => (Token::Elsewhere, end + bracket_len(&rest[end..])?),
                _ => (Token::Name, end),
            }
        } else {
            return None;
        };
        found.push((token, at..at + long));
        at += long;
    }
    Some(found)
}

const FAULTS: [&str; 9] = [
    "#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A", "#SPILL!", "#CALC!",
];

fn starts_fault(rest: &str) -> bool {
    fault_len(rest) > 0
}

fn fault_len(rest: &str) -> usize {
    let fault = FAULTS.iter().find(|fault| rest.starts_with(**fault));
    fault.map_or(0, |fault| fault.len())
}

/// How long the text in quotes is that `rest` begins with. Two quotes are one inside it.
fn quoted(rest: &str, quote: char) -> Option<usize> {
    let mut at = 1;
    loop {
        at += rest[at..].find(quote)? + 1;
        if !rest[at..].starts_with(quote) {
            return Some(at);
        }
        at += 1;
    }
}

fn array_len(rest: &str) -> Option<usize> {
    let mut at = 1;
    loop {
        match rest[at..].chars().next()? {
            '}' => return Some(at + 1),
            '"' => at += quoted(&rest[at..], '"')?,
            '{' | '(' => return None,
            letter => at += letter.len_utf8(),
        }
    }
}

fn bracket_len(rest: &str) -> Option<usize> {
    let mut open = 0;
    let mut letters = rest.char_indices();
    while let Some((at, letter)) = letters.next() {
        match letter {
            '\'' => drop(letters.next()),
            '[' => open += 1,
            ']' if open == 1 => return Some(at + 1),
            ']' => open -= 1,
            _ => {}
        }
    }
    None
}

fn number_len(rest: &str) -> Option<usize> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut long = digits(rest);
    if rest[long..].starts_with('.') {
        long += 1 + digits(&rest[long + 1..]);
    }
    if rest[long..].starts_with(['e', 'E']) {
        let sign = usize::from(rest[long + 1..].starts_with(['+', '-']));
        let power = digits(&rest[long + 1 + sign..]);
        long += if power > 0 { 1 + sign + power } else { 0 };
    }
    let ends = !rest[long..].starts_with(is_word);
    (ends && rest[..long].parse::<f64>().is_ok()).then_some(long)
}

fn cells(rest: &str) -> Option<(Token<'_>, usize)> {
    let sheet = if rest.starts_with('\'') {
        let long = quoted(rest, '\'')?;
        rest[long..].starts_with('!').then_some(long)
    } else {
        let is_name = |letter: char| is_word(letter) && letter != '$' && letter != '?';
        let long = rest
            .find(|letter: char| !is_name(letter))
            .unwrap_or(rest.len());
        (long > 0 && rest[long..].starts_with('!')).then_some(long)
    };
    let start = sheet.map_or(0, |long| long + 1);
    let sheet = sheet.map(|long| &rest[..long]);
    if sheet.is_some_and(|sheet| sheet.contains('[')) {
        let (_, long) = cells(&rest[start..])?;
        return Some((Token::Elsewhere, start + long));
    }
    let (from, long) = Corner::read(&rest[start..])?;
    let end = start + long;
    let is_whole = |corner: &Corner| corner.row.is_some() && corner.column.is_some();
    if let Some(second) = rest[end..].strip_prefix(':')
        && let Some((to, more)) = Corner::read(second)
    {
        let alike =
            from.row.is_some() == to.row.is_some() && from.column.is_some() == to.column.is_some();
        if alike && !second[more..].starts_with('(') {
            let to = Some(to);
            return Some((Token::Cells(Cells { sheet, from, to }), end + 1 + more));
        }
    }
    // `LOG10(` is a function, and a letter alone a name.
    let ends = is_whole(&from) && !rest[end..].starts_with(['(', '[', '!']);
    let to = None;
    ends.then_some((Token::Cells(Cells { sheet, from, to }), end))
}
