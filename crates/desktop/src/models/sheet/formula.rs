//! Formulas as spreadsheets write them (`=SUM(B2:B9)*1.1`): read into something to work out, and
//! rewritten when the cells they name move.

use super::functions::Function;
use super::place::{Area, Place, column_name, column_of};

/// The deepest a formula may nest. No one writes deeper, and a file could.
const MAX_DEPTH: usize = 64;

/// Whether `cell` is a formula rather than a value.
pub fn is_formula(cell: &str) -> bool {
    cell.len() > 1 && cell.starts_with('=')
}

/// A formula, taken apart.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    Text(String),
    Bool(bool),
    Fault(Fault),
    /// An argument left out, as in `IF(A1,,2)`.
    Nothing,
    Cells(Cells),
    Negate(Box<Expr>),
    Percent(Box<Expr>),
    Operate(Operator, Box<Expr>, Box<Expr>),
    Call(Function, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
    Join,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

/// Why a cell has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fault {
    Unread,
    Name,
    Divide,
    Value,
    Reference,
    Missing,
    Number,
    Circle,
}

impl Fault {
    const ALL: [Self; 8] = [
        Self::Unread,
        Self::Name,
        Self::Divide,
        Self::Value,
        Self::Reference,
        Self::Missing,
        Self::Number,
        Self::Circle,
    ];

    /// What stands in the cell.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Unread => "#ERROR!",
            Self::Name => "#NAME?",
            Self::Divide => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Reference => "#REF!",
            Self::Missing => "#N/A",
            Self::Number => "#NUM!",
            Self::Circle => "#CIRCLE!",
        }
    }

    /// What is wrong, for someone who wants to mend it.
    pub fn why(self) -> &'static str {
        match self {
            Self::Unread => "This formula can't be read. Check its brackets, commas and quotes.",
            Self::Name => "This formula uses a name that isn't a function here.",
            Self::Divide => "This divides by zero or by an empty cell.",
            Self::Value => "This counts with a cell that holds no number.",
            Self::Reference => "This formula names a cell that is gone.",
            Self::Missing => "What this looks for isn't there.",
            Self::Number => "This has no number as its result.",
            Self::Circle => "This formula needs its own result.",
        }
    }

    pub fn of_sign(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|fault| fault.sign() == text)
    }
}

/// A cell a formula names, and which half of its name holds still when the formula is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    pub place: Place,
    pub fixed_row: bool,
    pub fixed_col: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cells {
    One(Reference),
    Between(Reference, Reference),
    /// `B:C`, down to the last row there is. The rows of the two mean nothing.
    Columns(Reference, Reference),
}

impl Cells {
    /// The cells meant, in a table of `rows` rows.
    pub fn area(&self, rows: usize) -> Area {
        match self {
            Self::One(cell) => Area::between(cell.place, cell.place),
            Self::Between(a, b) => Area::between(a.place, b.place),
            Self::Columns(a, b) => Area::between(
                Place::new(0, a.place.col),
                Place::new(rows.saturating_sub(1), b.place.col),
            ),
        }
    }

    /// As a formula names them.
    pub fn write(&self) -> String {
        let col = |r: &Reference| {
            let fixed = if r.fixed_col { "$" } else { "" };
            format!("{fixed}{}", column_name(r.place.col))
        };
        let cell = |r: &Reference| {
            let fixed = if r.fixed_row { "$" } else { "" };
            format!("{}{fixed}{}", col(r), r.place.row + 1)
        };
        match self {
            Self::One(a) => cell(a),
            Self::Between(a, b) => format!("{}:{}", cell(a), cell(b)),
            Self::Columns(a, b) => format!("{}:{}", col(a), col(b)),
        }
    }
}

// ---- Reading ----

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Fault(Fault),
    Cells(Cells),
    Sign(&'static str),
}

/// The tokens of `formula` after its `=`, with where each stands in it. `None` for a character
/// that belongs to no formula.
fn tokens(formula: &str) -> Option<Vec<(Token, std::ops::Range<usize>)>> {
    const SIGNS: [&str; 17] = [
        "<=", ">=", "<>", "+", "-", "*", "/", "^", "&", "=", "<", ">", "(", ")", ",", ";", "%",
    ];
    let mut found = Vec::new();
    let mut at = 1;
    while let Some(first) = formula[at..].chars().next() {
        let rest = &formula[at..];
        if first.is_whitespace() {
            at += first.len_utf8();
            continue;
        }
        let (token, len) = if let Some(sign) = SIGNS.iter().find(|sign| rest.starts_with(**sign)) {
            (Token::Sign(sign), sign.len())
        } else if first == '"' {
            let (text, len) = quoted(rest)?;
            (Token::Text(text), len)
        } else if first == '#' {
            let fault = Fault::ALL
                .into_iter()
                .find(|fault| rest.starts_with(fault.sign()))?;
            (Token::Fault(fault), fault.sign().len())
        } else if first.is_ascii_digit() || first == '.' {
            let len = number_len(rest);
            (Token::Number(rest[..len].parse().ok()?), len)
        } else if let Some((cells, len)) = cells(rest) {
            (Token::Cells(cells), len)
        } else if first.is_alphabetic() || first == '_' {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')))
                .unwrap_or(rest.len());
            (Token::Name(rest[..len].to_uppercase()), len)
        } else {
            return None;
        };
        found.push((token, at..at + len));
        at += len;
    }
    Some(found)
}

/// The text between the quotes `rest` starts with, and how long it is with them.
fn quoted(rest: &str) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if c != '"' {
            text.push(c);
        } else if chars.peek().is_some_and(|(_, next)| *next == '"') {
            chars.next();
            text.push('"');
        } else {
            return Some((text, at + 1));
        }
    }
    None
}

fn number_len(rest: &str) -> usize {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut len = digits(rest);
    if rest[len..].starts_with('.') {
        len += 1 + digits(&rest[len + 1..]);
    }
    if rest[len..].starts_with(['e', 'E']) {
        let sign = usize::from(rest[len + 1..].starts_with(['+', '-']));
        let power = digits(&rest[len + 1 + sign..]);
        if power > 0 {
            len += 1 + sign + power;
        }
    }
    len
}

/// The cells named at the start of `rest`, and how long the name is.
fn cells(rest: &str) -> Option<(Cells, usize)> {
    /// `$B$2`, or `$B` where `row` is not asked for.
    fn one(text: &str, row: bool) -> Option<(Reference, usize)> {
        let fixed_col = text.starts_with('$');
        let start = usize::from(fixed_col);
        let letters = text[start..]
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        let col = column_of(&text[start..start + letters])?;
        let mut len = start + letters;
        let mut place = Place::new(0, col);
        let mut fixed_row = false;
        if row {
            fixed_row = text[len..].starts_with('$');
            len += usize::from(fixed_row);
            let digits = text[len..].bytes().take_while(u8::is_ascii_digit).count();
            let number: usize = text[len..len + digits].parse().ok()?;
            place.row = number.checked_sub(1)?;
            len += digits;
        }
        // `LOG10(` is a function and `B2B` a name.
        let ends = !text[len..]
            .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '(' | '$' | '.'));
        ends.then_some((
            Reference {
                place,
                fixed_row,
                fixed_col,
            },
            len,
        ))
    }
    let two = |row: bool| {
        let (a, len) = one(rest, row)?;
        let after = rest[len..].trim_start();
        let second = after.strip_prefix(':')?.trim_start();
        let (b, more) = one(second, row)?;
        Some((a, b, rest.len() - second.len() + more))
    };
    if let Some((a, b, len)) = two(true) {
        return Some((Cells::Between(a, b), len));
    }
    if let Some((a, len)) = one(rest, true) {
        return Some((Cells::One(a), len));
    }
    let (a, b, len) = two(false)?;
    Some((Cells::Columns(a, b), len))
}

/// Reads `formula`, which starts with `=`.
pub fn read(formula: &str) -> Result<Expr, Fault> {
    let tokens = tokens(formula).ok_or(Fault::Unread)?;
    let mut reader = Reader {
        tokens: tokens.into_iter().map(|(token, _)| token).collect(),
        at: 0,
        depth: 0,
    };
    let expr = reader.compared()?;
    if reader.at < reader.tokens.len() {
        return Err(Fault::Unread);
    }
    Ok(expr)
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Reader {
    fn takes(&mut self, signs: &[&str]) -> Option<&'static str> {
        match self.tokens.get(self.at) {
            Some(Token::Sign(sign)) if signs.contains(sign) => {
                self.at += 1;
                Some(sign)
            }
            _ => None,
        }
    }

    /// Operands joined by any of `signs`, from the left.
    fn joined(
        &mut self,
        signs: &[&str],
        operand: fn(&mut Self) -> Result<Expr, Fault>,
    ) -> Result<Expr, Fault> {
        let mut left = operand(self)?;
        while let Some(sign) = self.takes(signs) {
            let operator = match sign {
                "+" => Operator::Add,
                "-" => Operator::Subtract,
                "*" => Operator::Multiply,
                "/" => Operator::Divide,
                "^" => Operator::Power,
                "&" => Operator::Join,
                "=" => Operator::Equal,
                "<>" => Operator::NotEqual,
                "<" => Operator::Less,
                "<=" => Operator::LessOrEqual,
                ">" => Operator::Greater,
                _ => Operator::GreaterOrEqual,
            };
            left = Expr::Operate(operator, Box::new(left), Box::new(operand(self)?));
        }
        Ok(left)
    }

    fn compared(&mut self) -> Result<Expr, Fault> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Fault::Unread);
        }
        let expr = self.joined(&["=", "<>", "<", "<=", ">", ">="], |this| {
            this.joined(&["&"], |this| {
                this.joined(&["+", "-"], |this| {
                    this.joined(&["*", "/"], |this| this.joined(&["^"], Self::signed))
                })
            })
        });
        self.depth -= 1;
        expr
    }

    /// A sign goes with its number before any power: `-2^2` is 4 in every spreadsheet.
    fn signed(&mut self) -> Result<Expr, Fault> {
        let mut minuses = 0;
        while let Some(sign) = self.takes(&["-", "+"]) {
            minuses += usize::from(sign == "-");
        }
        let mut expr = self.operand()?;
        while self.takes(&["%"]).is_some() {
            expr = Expr::Percent(Box::new(expr));
        }
        // Two stay: `--(B2="Food")` makes a number of TRUE.
        for _ in 0..minuses.min(2 - minuses % 2) {
            expr = Expr::Negate(Box::new(expr));
        }
        Ok(expr)
    }

    fn operand(&mut self) -> Result<Expr, Fault> {
        let token = self.tokens.get(self.at).cloned().ok_or(Fault::Unread)?;
        self.at += 1;
        match token {
            Token::Number(value) => Ok(Expr::Number(value)),
            Token::Text(text) => Ok(Expr::Text(text)),
            Token::Fault(fault) => Ok(Expr::Fault(fault)),
            Token::Cells(cells) => Ok(Expr::Cells(cells)),
            Token::Sign("(") => {
                let expr = self.compared()?;
                self.takes(&[")"]).ok_or(Fault::Unread)?;
                Ok(expr)
            }
            Token::Sign(_) => Err(Fault::Unread),
            Token::Name(name) => {
                if self.takes(&["("]).is_none() {
                    return match name.as_str() {
                        "TRUE" => Ok(Expr::Bool(true)),
                        "FALSE" => Ok(Expr::Bool(false)),
                        _ => Err(Fault::Name),
                    };
                }
                let arguments = self.arguments()?;
                match name.as_str() {
                    "TRUE" => Ok(Expr::Bool(true)),
                    "FALSE" => Ok(Expr::Bool(false)),
                    _ => Function::named(&name)
                        .map(|function| Expr::Call(function, arguments))
                        .ok_or(Fault::Name),
                }
            }
        }
    }

    /// What is between the brackets of a function, the first of which is read.
    fn arguments(&mut self) -> Result<Vec<Expr>, Fault> {
        let mut arguments = Vec::new();
        if self.takes(&[")"]).is_some() {
            return Ok(arguments);
        }
        loop {
            let left_out = matches!(self.tokens.get(self.at), Some(Token::Sign("," | ";" | ")")));
            arguments.push(if left_out {
                Expr::Nothing
            } else {
                self.compared()?
            });
            if self.takes(&[",", ";"]).is_none() {
                self.takes(&[")"]).ok_or(Fault::Unread)?;
                return Ok(arguments);
            }
        }
    }
}

impl Expr {
    /// Calls `seen` with every group of cells the formula names.
    pub fn cells(&self, seen: &mut impl FnMut(&Cells)) {
        match self {
            Self::Cells(cells) => seen(cells),
            Self::Negate(inner) | Self::Percent(inner) => inner.cells(seen),
            Self::Operate(_, a, b) => {
                a.cells(seen);
                b.cells(seen);
            }
            Self::Call(_, arguments) => {
                for argument in arguments {
                    argument.cells(seen);
                }
            }
            _ => {}
        }
    }
}

/// The cells a formula names and where in it each name stands, also while it is being written
/// and can't be read yet.
pub fn named_cells(formula: &str) -> Vec<(Cells, std::ops::Range<usize>)> {
    if !formula.starts_with('=') {
        return Vec::new();
    }
    // What is not closed yet is a text to its end, and names nothing.
    let mut end = formula.len();
    let found = loop {
        if let Some(found) = tokens(&formula[..end]) {
            break found;
        }
        match formula[..end].char_indices().next_back() {
            Some((at, _)) if at > 0 => end = at,
            _ => return Vec::new(),
        }
    };
    found
        .into_iter()
        .filter_map(|(token, at)| match token {
            Token::Cells(cells) => Some((cells, at)),
            _ => None,
        })
        .collect()
}

/// Whether a cell's name can stand at `caret` in `formula`: right after a sign or a bracket.
pub fn takes_cells(formula: &str, caret: usize) -> bool {
    let Some(before) = formula.get(..caret) else {
        return false;
    };
    // An odd number of quotes: inside a text.
    before.starts_with('=')
        && before.matches('"').count() % 2 == 0
        && before.trim_end().ends_with([
            '=', '+', '-', '*', '/', '^', '&', '<', '>', '(', ',', ';', ':',
        ])
}

/// `text` as it goes into a cell: a formula gets the brackets that were left open.
pub fn closed(text: &str) -> String {
    let open = |text: &str| is_formula(text) && read(text) == Err(Fault::Unread);
    if open(text) {
        let missing = text
            .matches('(')
            .count()
            .saturating_sub(text.matches(')').count());
        let whole = format!("{}{}", text.trim_end(), ")".repeat(missing));
        if !open(&whole) {
            return whole;
        }
    }
    text.to_owned()
}

// ---- Rewriting ----

/// Rows or columns that came or went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    RowsIn { at: usize, count: usize },
    RowsOut { at: usize, count: usize },
    ColsIn { at: usize, count: usize },
    ColsOut { at: usize, count: usize },
}

/// `formula` with every group of cells it names replaced by what `change` makes of it; those
/// that are gone become `#REF!`. `None` when it stays as it is.
fn rewrite(formula: &str, mut change: impl FnMut(Cells) -> Option<Cells>) -> Option<String> {
    let mut out = String::new();
    let mut done = 0;
    let mut changed = false;
    for (token, at) in tokens(formula)? {
        let Token::Cells(cells) = token else { continue };
        let new = change(cells);
        if new == Some(cells) {
            continue;
        }
        out.push_str(&formula[done..at.start]);
        match new {
            Some(cells) => out.push_str(&cells.write()),
            None => out.push_str(Fault::Reference.sign()),
        }
        done = at.end;
        changed = true;
    }
    out.push_str(&formula[done..]);
    changed.then_some(out)
}

/// `formula` as it reads in a cell `rows` further down and `cols` further right, the way a copied
/// formula does: names that are not fixed move along.
pub fn copied(formula: &str, rows: isize, cols: isize) -> String {
    let moved = |r: Reference, rows: isize| {
        let row = if r.fixed_row { 0 } else { rows };
        let col = if r.fixed_col { 0 } else { cols };
        let place = Place::new(
            r.place.row.checked_add_signed(row)?,
            r.place.col.checked_add_signed(col)?,
        );
        Some(Reference { place, ..r })
    };
    rewrite(formula, |cells| {
        Some(match cells {
            Cells::One(a) => Cells::One(moved(a, rows)?),
            Cells::Between(a, b) => Cells::Between(moved(a, rows)?, moved(b, rows)?),
            Cells::Columns(a, b) => Cells::Columns(moved(a, 0)?, moved(b, 0)?),
        })
    })
    .unwrap_or_else(|| formula.to_owned())
}

/// The formula of the cell at `place` after rows or columns of its table came or went: it goes on
/// naming the cells it named. One that sums up what is before it also takes in what comes in
/// between, so a new row over a total counts. `None` when it stays as it is.
pub fn after(formula: &str, place: Place, moved: Moved) -> Option<String> {
    let (by_row, at, count, goes) = match moved {
        Moved::RowsIn { at, count } => (true, at, count, false),
        Moved::RowsOut { at, count } => (true, at, count, true),
        Moved::ColsIn { at, count } => (false, at, count, false),
        Moved::ColsOut { at, count } => (false, at, count, true),
    };
    let line = |r: &Reference| if by_row { r.place.row } else { r.place.col };
    let on = |r: Reference, line: usize| {
        let place = if by_row {
            Place::new(line, r.place.col)
        } else {
            Place::new(r.place.row, line)
        };
        Reference { place, ..r }
    };
    let own = if by_row { place.row } else { place.col };
    // Where the lines from `a` to `b` are now, if any of them is left.
    let now = |a: usize, b: usize| -> Option<(usize, usize)> {
        if !goes {
            let sums_up = a < b && b + 1 == at && own >= at;
            let pushed = |line| if line >= at { line + count } else { line };
            return Some((pushed(a), if sums_up { b + count } else { pushed(b) }));
        }
        let end = at + count;
        if a >= at && b < end {
            return None;
        }
        let start = match a {
            a if a < at => a,
            a if a < end => at,
            a => a - count,
        };
        let last = match b {
            b if b < at => b,
            b if b < end => at - 1,
            b => b - count,
        };
        Some((start, last))
    };
    rewrite(formula, |cells| {
        let pair = |a: Reference, b: Reference| {
            let ordered = line(&a) <= line(&b);
            let (first, last) = if ordered { (a, b) } else { (b, a) };
            let (start, end) = now(line(&first), line(&last))?;
            let (first, last) = (on(first, start), on(last, end));
            Some(if ordered {
                (first, last)
            } else {
                (last, first)
            })
        };
        match cells {
            Cells::One(a) => now(line(&a), line(&a)).map(|(line, _)| Cells::One(on(a, line))),
            Cells::Between(a, b) => pair(a, b).map(|(a, b)| Cells::Between(a, b)),
            // Whole columns have every row, whatever comes and goes.
            Cells::Columns(..) if by_row => Some(cells),
            Cells::Columns(a, b) => pair(a, b).map(|(a, b)| Cells::Columns(a, b)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_formula_that_is_none_is_said_to_be_unread() {
        for formula in [
            "=",
            "=1+",
            "=(1",
            "=1)",
            "=SUM(1",
            "=\"open",
            "=1 2",
            "=A1 B2",
            "=€",
            "=,",
            "=SUM(1 2)",
        ] {
            assert_eq!(read(formula), Err(Fault::Unread), "{formula}");
        }
        assert_eq!(read("=NOSUCH(1)"), Err(Fault::Name));
        assert_eq!(read("=Total"), Err(Fault::Name));
        assert_eq!(read(&format!("={}1", "(".repeat(5000))), Err(Fault::Unread));
        assert!(is_formula("=1") && !is_formula("=") && !is_formula("1=1"));
    }

    #[test]
    fn a_name_with_a_bracket_is_a_function_and_letters_with_digits_a_cell() {
        assert!(matches!(read("=LOG10(100)"), Ok(Expr::Call(..))));
        assert!(matches!(read("=LOG10"), Ok(Expr::Cells(Cells::One(_)))));
        assert!(matches!(read("=sum(b2:b9; 3)"), Ok(Expr::Call(_, args)) if args.len() == 2));
        assert_eq!(read("=true"), Ok(Expr::Bool(true)));
    }

    #[test]
    fn brackets_left_open_are_closed() {
        for (text, expected) in [
            ("=SUM(B2:B9", "=SUM(B2:B9)"),
            ("=IF(A1>1,SUM(B2:B9", "=IF(A1>1,SUM(B2:B9))"),
            ("=SUM(B2:B9)", "=SUM(B2:B9)"),
            ("=1+", "=1+"),
            ("=(1+", "=(1+"),
            ("(open", "(open"),
        ] {
            assert_eq!(closed(text), expected);
        }
    }

    #[test]
    fn a_copied_formula_names_the_cells_that_far_away() {
        for (formula, rows, cols, expected) in [
            ("=B2*C2", 3, 0, "=B5*C5"),
            ("=B2*$C$1", 1, 1, "=C3*$C$1"),
            ("=$B2+B$2", 2, 2, "=$B4+D$2"),
            ("=SUM(B2:B9)", 0, 1, "=SUM(C2:C9)"),
            ("=SUM(B:C)", 4, 1, "=SUM(C:D)"),
            ("=A1 & \"A1\"", 1, 0, "=A2 & \"A1\""),
            ("=A1", -1, 0, "=#REF!"),
            ("=sum( b2 : b3 )", 1, 0, "=sum( B3:B4 )"),
            ("=1+2", 5, 5, "=1+2"),
        ] {
            assert_eq!(copied(formula, rows, cols), expected, "{formula}");
        }
    }

    #[test]
    fn formulas_follow_their_cells_when_rows_and_columns_come_and_go() {
        let rows_in = Moved::RowsIn { at: 3, count: 2 };
        let rows_out = Moved::RowsOut { at: 3, count: 2 };
        for (formula, moved, expected) in [
            ("=B2", rows_in, None),
            ("=B4", rows_in, Some("=B6")),
            ("=$B$4", rows_in, Some("=$B$6")),
            ("=SUM(B2:B9)", rows_in, Some("=SUM(B2:B11)")),
            ("=SUM(B9:B2)", rows_in, Some("=SUM(B11:B2)")),
            ("=SUM(B:B)", rows_in, None),
            ("=B4", rows_out, Some("=#REF!")),
            ("=B6", rows_out, Some("=B4")),
            ("=SUM(B2:B9)", rows_out, Some("=SUM(B2:B7)")),
            ("=SUM(B4:B9)", rows_out, Some("=SUM(B4:B7)")),
            ("=SUM(B2:B5)", rows_out, Some("=SUM(B2:B3)")),
            ("=SUM(B4:B5)", rows_out, Some("=SUM(#REF!)")),
            (
                "=SUM(B2:D2)",
                Moved::ColsIn { at: 2, count: 1 },
                Some("=SUM(B2:E2)"),
            ),
            (
                "=SUM(B:D)",
                Moved::ColsOut { at: 1, count: 1 },
                Some("=SUM(B:C)"),
            ),
            ("=C2", Moved::ColsOut { at: 0, count: 1 }, Some("=B2")),
        ] {
            let place = Place::new(20, 20);
            assert_eq!(
                after(formula, place, moved).as_deref(),
                expected,
                "{formula}"
            );
        }
    }

    #[test]
    fn a_new_row_over_a_total_counts_but_a_running_total_stays() {
        let moved = Moved::RowsIn { at: 5, count: 1 };
        let total = after("=SUM(B2:B5)", Place::new(5, 1), moved);
        assert_eq!(total.as_deref(), Some("=SUM(B2:B6)"));
        assert_eq!(after("=SUM(B$2:B5)", Place::new(4, 2), moved), None);
        assert_eq!(after("=B5", Place::new(5, 1), moved), None);
    }

    #[test]
    fn a_formula_being_written_shows_its_cells_and_takes_more() {
        let names = |formula| -> Vec<_> {
            named_cells(formula)
                .into_iter()
                .map(|(cells, at)| (cells.area(10).name(), at))
                .collect()
        };
        assert_eq!(
            names("=SUM(B2:B9)*C1"),
            [("B2:B9".to_owned(), 5..10), ("C1".to_owned(), 12..14)]
        );
        assert_eq!(names("=B2&\"open"), [("B2".to_owned(), 1..3)]);
        assert_eq!(names("=SUM(A:A"), [("A1:A10".to_owned(), 5..8)]);
        assert_eq!(names("B2"), []);
        for (formula, takes) in [
            ("=", true),
            ("=SUM(", true),
            ("=B2+ ", true),
            ("=B2", false),
            ("=\"(", false),
            ("SUM(", false),
        ] {
            assert_eq!(takes_cells(formula, formula.len()), takes, "{formula}");
        }
    }
}
