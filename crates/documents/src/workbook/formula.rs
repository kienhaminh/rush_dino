//! A formula taken apart as far as it takes to move it, to find the cells it reads, and to write
//! it so that Excel opens the file.

use std::ops::Range;

use super::formulas::{letters, place};

pub(super) const MOST_ROWS: u32 = 1_048_576;
pub(super) const MOST_COLUMNS: u32 = 16_384;
/// Excel's own limits.
const MOST_LETTERS: usize = 8192;
const MOST_ARGUMENTS: usize = 255;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token<'a> {
    Number,
    Text,
    Fault,
    /// `{1,2;3,4}`
    Array,
    Cells(Cells<'a>),
    /// A function, up to its bracket.
    Function(&'a str),
    /// A name someone gave to cells or to a value.
    Name(&'a str),
    /// Cells of a table by the names of its columns, or of another file.
    Elsewhere,
    Sign(&'a str),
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

/// Rows and columns, from and to, both counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Area {
    pub rows: (u32, u32),
    pub columns: (u32, u32),
}

impl Area {
    pub fn has(&self, row: u32, column: u32) -> bool {
        (self.rows.0..=self.rows.1).contains(&row)
            && (self.columns.0..=self.columns.1).contains(&column)
    }

    /// Such as `A1:C9`, or `B2` for one cell.
    pub fn name(&self) -> String {
        let corner = |row, column| format!("{}{row}", letters(column));
        let from = corner(self.rows.0, self.columns.0);
        if self.is_one() {
            return from;
        }
        format!("{from}:{}", corner(self.rows.1, self.columns.1))
    }

    pub fn is_one(&self) -> bool {
        self.rows.0 == self.rows.1 && self.columns.0 == self.columns.1
    }
}

impl Cells<'_> {
    pub fn area(&self) -> Area {
        let to = self.to.unwrap_or(self.from);
        let span = |a: Option<(u32, bool)>, b: Option<(u32, bool)>, most: u32| match (a, b) {
            (Some((a, _)), Some((b, _))) => (a.min(b), a.max(b)),
            _ => (1, most),
        };
        Area {
            rows: span(self.from.row, to.row, MOST_ROWS),
            columns: span(self.from.column, to.column, MOST_COLUMNS),
        }
    }

    /// The name of the sheet without what quotes do to it.
    pub fn sheet_name(&self) -> Option<String> {
        let name = self.sheet?;
        let inside = name
            .strip_prefix('\'')
            .and_then(|name| name.strip_suffix('\''));
        Some(inside.map_or_else(|| name.to_owned(), |name| name.replace("''", "'")))
    }

    /// The cells so many rows and columns on, without the sheet. `None` past the edge.
    pub fn moved(&self, rows: i64, columns: i64, fixed_too: bool) -> Option<String> {
        let corner = |corner: &Corner| {
            let to = |part: Option<(u32, bool)>, by: i64, most: i64| match part {
                None => Some(None),
                Some((at, fixed)) => {
                    let at = i64::from(at) + if fixed && !fixed_too { 0 } else { by };
                    (1..=most).contains(&at).then_some(Some((at as u32, fixed)))
                }
            };
            let row = to(corner.row, rows, MOST_ROWS.into())?;
            // Several sheets side by side are wider than one.
            let column = to(corner.column, columns, 18_278)?;
            Some(Corner { row, column }.write())
        };
        let from = corner(&self.from)?;
        Some(match &self.to {
            Some(to) => format!("{from}:{}", corner(to)?),
            None => from,
        })
    }
}

impl Corner {
    pub fn write(&self) -> String {
        let fixed = |fixed: bool| if fixed { "$" } else { "" };
        let column = self.column.map_or(String::new(), |(at, still)| {
            format!("{}{}", fixed(still), letters(at))
        });
        let row = self
            .row
            .map_or(String::new(), |(at, still)| format!("{}{at}", fixed(still)));
        column + &row
    }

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
            (Token::Sign(sign), sign.len())
        } else if matches!(first, '@' | '#') && !starts_fault(rest) {
            (Token::Sign(&rest[..1]), 1)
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
                // Another file, by its number here.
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
                Some('(') => (Token::Function(&rest[..end]), end + 1),
                Some('[') => (Token::Elsewhere, end + bracket_len(&rest[end..])?),
                _ => (Token::Name(&rest[..end]), end),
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

/// Whether a cell can hold this as what went wrong.
pub(super) fn is_fault(text: &str) -> bool {
    FAULTS.contains(&text)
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
            // A bracket in the name of a column comes after this.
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
    if let Some(second) = rest[end..].strip_prefix(':') {
        if let Some((to, more)) = Corner::read(second) {
            let alike = from.row.is_some() == to.row.is_some()
                && from.column.is_some() == to.column.is_some();
            if alike && !second[more..].starts_with('(') {
                let to = Some(to);
                return Some((Token::Cells(Cells { sheet, from, to }), end + 1 + more));
            }
        }
    }
    // `LOG10(` is a function, and a letter alone a name.
    let ends = is_whole(&from) && !rest[end..].starts_with(['(', '[', '!']);
    let to = None;
    ends.then_some((Token::Cells(Cells { sheet, from, to }), end))
}

/// The formula so many rows and columns on, as Excel fills it. What then has no cell to name
/// says so.
pub(super) fn moved(formula: &str, rows: i64, columns: i64) -> Option<String> {
    let mut out = String::with_capacity(formula.len());
    let mut reached = 0;
    for (token, at) in tokens(formula)? {
        if let Token::Cells(cells) = token {
            out.push_str(&formula[reached..at.start]);
            if let Some(sheet) = cells.sheet {
                out.push_str(&format!("{sheet}!"));
            }
            let moved = cells.moved(rows, columns, false);
            out.push_str(moved.as_deref().unwrap_or("#REF!"));
            reached = at.end;
        }
    }
    out.push_str(&formula[reached..]);
    Some(out)
}

/// Functions younger than the file format, which has a mark for them.
const LATER: &str = " ACOT ACOTH AGGREGATE ARABIC BASE BINOM.DIST BINOM.INV BITAND BITOR BITXOR \
    BYCOL BYROW CEILING.MATH CHOOSECOLS CHOOSEROWS CONCAT CONFIDENCE.NORM CONFIDENCE.T COT COTH \
    COVARIANCE.P COVARIANCE.S CSC CSCH DAYS DECIMAL DROP EXPAND EXPON.DIST FILTERXML FLOOR.MATH \
    FORECAST.LINEAR FORMULATEXT HSTACK IFNA IFS ISFORMULA ISOWEEKNUM LAMBDA LET MAKEARRAY MAP \
    MAXIFS MINIFS MODE.MULT MODE.SNGL MUNIT NORM.DIST NORM.INV NORM.S.DIST NORM.S.INV \
    NUMBERVALUE PDURATION PERCENTILE.EXC PERCENTILE.INC PERCENTRANK.EXC PERCENTRANK.INC \
    POISSON.DIST QUARTILE.EXC QUARTILE.INC RANDARRAY RANK.AVG RANK.EQ REDUCE RRI SCAN SEC SECH \
    SEQUENCE SHEET SHEETS SORTBY STDEV.P STDEV.S SWITCH T.DIST T.INV T.TEST TAKE TEXTAFTER \
    TEXTBEFORE TEXTJOIN TEXTSPLIT TOCOL TOROW UNICHAR UNICODE UNIQUE VAR.P VAR.S VSTACK \
    WEBSERVICE WRAPCOLS WRAPROWS XLOOKUP XMATCH XOR ";
/// These have a second mark.
const LATEST: &str = " FILTER SORT ";
/// Functions that fill as many cells as they find. Only Excel itself can lay those out.
const FILLING: &str = " BYCOL BYROW CHOOSECOLS CHOOSEROWS DROP EXPAND FILTER HSTACK MAKEARRAY MAP \
    MUNIT RANDARRAY SCAN SEQUENCE SORT SORTBY TAKE TEXTSPLIT TOCOL TOROW TRANSPOSE UNIQUE VSTACK \
    WRAPCOLS WRAPROWS ";

fn is_among(list: &str, name: &str) -> bool {
    list.contains(&format!(" {name} "))
}

/// The mark a function has in the file.
pub fn mark(name: &str) -> &'static str {
    match name {
        name if is_among(LATEST, name) => "_xlfn._xlws.",
        name if is_among(LATER, name) => "_xlfn.",
        _ => "",
    }
}

/// The fewest and the most arguments a function takes, for those most used. Excel does not open
/// a file with a formula that has others.
pub fn arguments_of(name: &str) -> (usize, usize) {
    const MANY: usize = MOST_ARGUMENTS;
    match name {
        "NA" | "NOW" | "PI" | "RAND" | "TODAY" => (0, 0),
        "TRUE" | "FALSE" => (0, 0),
        "COLUMN" | "ROW" => (0, 1),
        "ABS" | "COLUMNS" | "COUNTBLANK" | "DAY" | "EXP" | "HOUR" | "INT" | "ISBLANK" | "ISERR"
        | "ISERROR" | "ISNA" | "ISNUMBER" | "ISTEXT" | "LEN" | "LN" | "LOG10" | "LOWER"
        | "MINUTE" | "MONTH" | "NOT" | "PROPER" | "ROWS" | "SECOND" | "SIGN" | "SQRT"
        | "TO_DATE" | "TO_PERCENT" | "TRANSPOSE" | "TRIM" | "UPPER" | "VALUE" | "YEAR" => (1, 1),
        "CEILING" | "FLOOR" | "LEFT" | "LOG" | "RIGHT" | "ROUND" | "ROUNDDOWN" | "ROUNDUP" => {
            (1, 2)
        }
        "INDIRECT" | "TRUNC" | "WEEKDAY" | "WEEKNUM" => (1, 2),
        "COUNTIF" | "DAYS" | "EDATE" | "EOMONTH" | "IFERROR" | "IFNA" | "LARGE" | "MOD"
        | "POWER" | "RANDBETWEEN" | "REPT" | "SMALL" | "TEXT" => (2, 2),
        "AVERAGEIF" | "FIND" | "HYPERLINK" | "MATCH" | "NETWORKDAYS" | "RANK" | "SEARCH"
        | "SUMIF" | "WORKDAY" => (if name == "HYPERLINK" { 1 } else { 2 }, 3),
        // Without its third, a condition that is not met gives FALSE.
        "IF" => (2, 3),
        "INDEX" => (2, 4),
        "DATE" | "DATEDIF" | "MID" | "TIME" => (3, 3),
        "HLOOKUP" | "SUBSTITUTE" | "VLOOKUP" => (3, 4),
        "FV" | "NPER" | "OFFSET" | "PMT" | "PV" => (3, 5),
        "XLOOKUP" => (3, 6),
        "COUNTIFS" | "IFS" => (2, MANY),
        "AVERAGEIFS" | "MAXIFS" | "MINIFS" | "SUMIFS" | "SWITCH" | "TEXTJOIN" => (3, MANY),
        "AND" | "AVERAGE" | "CONCAT" | "CONCATENATE" | "COUNT" | "COUNTA" | "MAX" | "MEDIAN"
        | "MIN" | "OR" | "PRODUCT" | "SUM" | "SUMPRODUCT" => (1, MANY),
        _ => (0, MANY),
    }
}

/// A formula as a file holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checked {
    pub text: String,
    /// It counts with whole areas where one value belongs, which Excel does only when told.
    pub is_array: bool,
}

/// Reads a formula someone typed, without its `=`. Excel does not open a file with a formula it
/// cannot read, so whatever is wrong with one is said here.
pub(super) fn checked(formula: &str) -> Result<Checked, String> {
    let problem = |why: &str| format!("The formula ={formula} {why}");
    if formula.chars().count() > MOST_LETTERS {
        return Err("A formula can have 8192 letters at most".into());
    }
    let unread = || problem("cannot be read: check its quotes, commas and brackets");
    let tokens = tokens(formula).ok_or_else(unread)?;
    let mut out = String::new();
    let mut is_array = false;
    // The open brackets: the function each belongs to, and its arguments so far.
    let mut open: Vec<(Option<String>, usize)> = Vec::new();
    // Whether a value is what may come next.
    let mut wants = true;
    let mut last = None;
    for (index, (token, at)) in tokens.iter().enumerate() {
        let text = &formula[at.clone()];
        let left_out = |open: &[(Option<String>, usize)]| {
            matches!(open.last(), Some((Some(_), _))) && matches!(last, Some("(" | ","))
        };
        match token {
            Token::Sign("+" | "-" | "@") if wants => {}
            Token::Sign("(") if wants => open.push((None, 1)),
            Token::Function(name) if wants => {
                let name = name
                    .trim_start_matches("_xlfn.")
                    .trim_start_matches("_xlws.");
                let name = name.to_uppercase();
                if index == 0 && is_among(FILLING, &name) {
                    return Err(problem(&format!(
                        "gives many cells, and only Excel can lay those out: write a formula or \
                         a value for each cell instead of {name}"
                    )));
                }
                is_array |= is_among(FILLING, &name);
                out.push_str(&format!("{}{name}(", mark(&name)));
                open.push((Some(name), 1));
                last = Some("(");
                continue;
            }
            Token::Sign("," | ";") if !wants || left_out(&open) => {
                let Some(call) = open.last_mut() else {
                    return Err(unread());
                };
                call.1 += 1;
                out.push(',');
                (wants, last) = (true, Some(","));
                continue;
            }
            Token::Sign(")") if !wants || left_out(&open) => {
                let Some((name, count)) = open.pop() else {
                    return Err(problem("closes a bracket that is not open"));
                };
                if let Some(name) = name {
                    let count = if last == Some("(") { 0 } else { count };
                    let (least, most) = arguments_of(&name);
                    if !(least..=most).contains(&count) {
                        return Err(problem(&format!(
                            "gives {name} {count} arguments, which it does not take"
                        )));
                    }
                }
                wants = false;
            }
            Token::Sign("%" | "#") if !wants => {}
            Token::Sign(
                "+" | "-" | "*" | "/" | "^" | "&" | "=" | "<>" | "<" | "<=" | ">" | ">=" | ":",
            ) if !wants => {
                wants = true;
            }
            Token::Sign(_) => return Err(unread()),
            Token::Cells(cells) if wants => {
                let sign = |token: Option<&(Token, Range<usize>)>| {
                    let signs = [
                        "+", "-", "*", "/", "^", "&", "=", "<>", "<", "<=", ">", ">=",
                    ];
                    matches!(token, Some((Token::Sign(sign), _)) if signs.contains(sign))
                };
                let before = index.checked_sub(1).and_then(|before| tokens.get(before));
                let counts = sign(before) || sign(tokens.get(index + 1));
                let in_sums = open
                    .iter()
                    .any(|(name, _)| name.as_deref() == Some("SUMPRODUCT"));
                is_array |= cells.to.is_some() && counts && !in_sums;
                wants = false;
            }
            _ if wants => wants = false,
            _ => return Err(unread()),
        }
        last = None;
        let is_reference = matches!(token, Token::Cells(cells) if cells.sheet.is_none());
        out.push_str(&if is_reference {
            text.to_uppercase()
        } else {
            text.to_owned()
        });
    }
    if wants {
        return Err(problem("ends before it is whole"));
    }
    if !open.is_empty() {
        return Err(problem("leaves a bracket open"));
    }
    Ok(Checked {
        text: out,
        is_array,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_moves_as_excel_fills_it() {
        for (formula, there) in [
            ("C2*$D2+D$2-$H$1", "D5*$D5+E$2-$H$1"),
            ("SUM(A1:B$9)", "SUM(B4:C$9)"),
            ("SUM(A:$B)+SUM(2:$4)", "SUM(B:$B)+SUM(5:$4)"),
            (
                "'Năm ''26 A1'!A1&\"A1\"&Bảng!B2",
                "'Năm ''26 A1'!B4&\"A1\"&Bảng!C5",
            ),
            ("LOG10(A1)+Thuế*{1,2}", "LOG10(B4)+Thuế*{1,2}"),
            ("Table1[A1]+[1]Khác!A1", "Table1[A1]+[1]Khác!A1"),
        ] {
            assert_eq!(moved(formula, 3, 1).as_deref(), Some(there));
        }
        assert_eq!(moved("A1+B9", -3, 0).as_deref(), Some("#REF!+B6"));
    }

    // Failure cases: Excel says that the file is damaged because of a comma or a bracket, does not
    // know a newer function, or takes one cell of an area that was to be counted whole.
    #[test]
    fn a_formula_is_written_as_the_file_needs_it() {
        let text = |formula: &str| checked(formula).map(|checked| checked.text);
        for (typed, written) in [
            ("sum(e2:e5; 3)", "SUM(E2:E5,3)"),
            ("IF(A1>0,,\"a;b\")", "IF(A1>0,,\"a;b\")"),
            ("XLOOKUP(A1,B:B,C:C)", "_xlfn.XLOOKUP(A1,B:B,C:C)"),
            (
                "COUNTA(_xlfn._xlws.FILTER(A1:A9,B1:B9))",
                "COUNTA(_xlfn._xlws.FILTER(A1:A9,B1:B9))",
            ),
            ("-(1+2)%*Bảng!a1", "-(1+2)%*Bảng!a1"),
            ("TODAY()-3", "TODAY()-3"),
        ] {
            assert_eq!(text(typed).as_deref(), Ok(written));
        }
        for wrong in [
            "SUM(A1:A3",
            "SUM(A1))",
            "1+",
            "A1 B1 C",
            "IF(A1)",
            "TODAY(1)",
            "\"a",
            "1,2",
            "A1+*2",
            "",
        ] {
            assert!(text(wrong).is_err(), "{wrong}");
        }
        assert!(text("FILTER(A1:A9,B1:B9>2)")
            .unwrap_err()
            .contains("each cell"));
        for (formula, is_array) in [
            ("SUM(IF(A1:A9>2,B1:B9))", true),
            ("SUM(A1:A9*2)", true),
            ("SUMPRODUCT((A1:A9>2)*B1:B9)", false),
            ("SUM(A1:A9)*2", false),
        ] {
            assert_eq!(checked(formula).unwrap().is_array, is_array, "{formula}");
        }
    }

    #[test]
    fn the_cells_a_formula_reads_are_known() {
        let read = |formula: &str| {
            let tokens = tokens(formula).unwrap().into_iter();
            let cells = tokens.filter_map(|(token, _)| match token {
                Token::Cells(cells) => Some((cells.sheet_name(), cells.area())),
                _ => None,
            });
            cells.collect::<Vec<_>>()
        };
        let area = |rows, columns| Area { rows, columns };
        assert_eq!(
            read("'Tháng ''1'!B9:$A2*C:C"),
            [
                (Some("Tháng '1".into()), area((2, 9), (1, 2))),
                (None, area((1, MOST_ROWS), (3, 3))),
            ]
        );
    }
}
