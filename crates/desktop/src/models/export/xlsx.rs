//! A table as an Excel workbook: numbers, dates and amounts as such, and formulas that go on
//! working, each with its result for whoever opens the file without working it out.
use std::collections::HashMap;
use std::fmt::Write as _;

use super::package::{Package, RELATIONS, Relation, escaped};
use crate::models::sheet::formula::{self, Cells, Expr, Fault, Operator};
use crate::models::sheet::number::{DateLook, Habits, Kind, Look, Number, Order};
use crate::models::sheet::{Place, Results, Sheet, Value};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const MOST_ROWS: usize = 1_048_576;
const MOST_COLUMNS: usize = 16_384;
const MOST_CHARACTERS: usize = 32_767;
/// Excel takes 1900 for a leap year, so its days match only after that February.
const FIRST_DAY: f64 = 61.0;
/// The formats a workbook adds are numbered from here.
const OWN_FORMATS: usize = 164;
/// Columns are as wide as what they hold, within these, in characters.
const NARROWEST: usize = 9;
const WIDEST: usize = 48;

/// The table as a workbook with one sheet called `name`. `results` is what its formulas give.
pub fn workbook(sheet: &Sheet, results: &Results, name: &str) -> Result<Vec<u8>, String> {
    if sheet.len() > MOST_ROWS || sheet.width() > MOST_COLUMNS {
        return Err(format!(
            "An Excel sheet holds at most {MOST_ROWS} rows and {MOST_COLUMNS} columns"
        ));
    }
    let habits: Vec<_> = (0..sheet.width()).map(|col| sheet.habits(col)).collect();
    let header = sheet.len() > 1 && sheet.has_header_by(&habits);
    let mut book = Book::default();
    let rows = book.rows(sheet, results, &habits, header)?;
    let pane = if header {
        "<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>"
    } else {
        ""
    };
    let columns: String =
        book.widths
            .iter()
            .enumerate()
            .fold(String::new(), |mut all, (col, width)| {
                let (col, width) = (col + 1, (*width).clamp(NARROWEST, WIDEST) + 2);
                let _ = write!(
                    all,
                    "<col min=\"{col}\" max=\"{col}\" width=\"{width}\" customWidth=\"1\"/>"
                );
                all
            });
    let columns = if columns.is_empty() {
        columns
    } else {
        format!("<cols>{columns}</cols>")
    };
    let mut file = Package::new();
    file.relations(
        "",
        &[Relation::new("rId1", "officeDocument", "xl/workbook.xml")],
    )?;
    file.part(
        "xl/workbook.xml",
        "officedocument.spreadsheetml.sheet.main",
        &format!(
            "<workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELATIONS}\"><sheets>\
             <sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
            escaped(&sheet_name(name))
        ),
    )?;
    file.relations(
        "xl/workbook.xml",
        &[
            Relation::new("rId1", "worksheet", "worksheets/sheet1.xml"),
            Relation::new("rId2", "styles", "styles.xml"),
            Relation::new("rId3", "sharedStrings", "sharedStrings.xml"),
        ],
    )?;
    file.part(
        "xl/worksheets/sheet1.xml",
        "officedocument.spreadsheetml.worksheet",
        &format!(
            "<worksheet xmlns=\"{MAIN}\"><sheetViews><sheetView workbookViewId=\"0\">{pane}\
             </sheetView></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{columns}\
             <sheetData>{rows}</sheetData></worksheet>"
        ),
    )?;
    file.part(
        "xl/styles.xml",
        "officedocument.spreadsheetml.styles",
        &book.styles(),
    )?;
    file.part(
        "xl/sharedStrings.xml",
        "officedocument.spreadsheetml.sharedStrings",
        &format!("<sst xmlns=\"{MAIN}\">{}</sst>", book.texts),
    )?;
    file.finish()
}

/// `name` as Excel lets a sheet be called.
fn sheet_name(name: &str) -> String {
    let odd = |c: char| matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\') || c.is_control();
    let name = name.replace(odd, " ");
    let name: String = name.trim().trim_matches('\'').chars().take(31).collect();
    match name.trim() {
        "" => "Sheet1".to_owned(),
        // Excel keeps this one for itself.
        name if name.eq_ignore_ascii_case("history") => format!("{name} 1"),
        name => name.to_owned(),
    }
}

/// How a cell looks, by its place in the list of styles.
type Style = usize;
const PLAIN: Style = 0;
const HEADER: Style = 1;
/// A text of several lines.
const LINES: Style = 2;
/// The styles of numbers follow.
const NUMBERS: Style = 3;

/// What the parts of the workbook share.
#[derive(Default)]
struct Book {
    /// Number formats in the order of their styles.
    formats: Vec<String>,
    texts: String,
    text_at: HashMap<String, usize>,
    widths: Vec<usize>,
}

impl Book {
    fn rows(
        &mut self,
        sheet: &Sheet,
        results: &Results,
        habits: &[Habits],
        header: bool,
    ) -> Result<String, String> {
        self.widths = vec![0; sheet.width()];
        let mut out = String::new();
        for (row, cells) in sheet.rows().enumerate() {
            let _ = write!(out, "<row r=\"{}\">", row + 1);
            for (col, raw) in cells.iter().enumerate() {
                let place = Place::new(row, col);
                if raw.is_empty() {
                    continue;
                }
                if raw.chars().count() > MOST_CHARACTERS {
                    return Err(format!(
                        "{} holds more text than a cell of Excel can",
                        place.name()
                    ));
                }
                let at = place.name();
                if header && row == 0 {
                    self.seen(col, raw);
                    self.text(&mut out, &at, HEADER, raw);
                    continue;
                }
                match results.get(place) {
                    // A text that starts with `=` and is no formula.
                    Some(Value::Fault(Fault::Unread | Fault::Name)) => {
                        self.value(&mut out, col, &at, &Value::Nothing, raw);
                    }
                    Some(value) => match excel_formula(raw) {
                        Some((written, array)) => {
                            self.formula(&mut out, col, &at, value, &written, array);
                        }
                        None => self.value(&mut out, col, &at, value, &value.show()),
                    },
                    None => {
                        let value = Value::of_cell(raw, habits[col]);
                        self.value(&mut out, col, &at, &value, raw);
                    }
                }
            }
            out.push_str("</row>");
        }
        Ok(out)
    }

    /// A column is at least as wide as `text`.
    fn seen(&mut self, col: usize, text: &str) {
        let long = text.lines().map(|line| line.chars().count()).max();
        self.widths[col] = self.widths[col].max(long.unwrap_or(0));
    }

    fn text(&mut self, out: &mut String, at: &str, style: Style, text: &str) {
        let next = self.text_at.len();
        let known = *self.text_at.entry(text.to_owned()).or_insert(next);
        if known == next {
            let _ = write!(
                self.texts,
                "<si><t xml:space=\"preserve\">{}</t></si>",
                escaped(&without_codes(text))
            );
        }
        let _ = write!(
            out,
            "<c r=\"{at}\" s=\"{style}\" t=\"s\"><v>{known}</v></c>"
        );
    }

    fn value(&mut self, out: &mut String, col: usize, at: &str, value: &Value, raw: &str) {
        self.seen(col, raw);
        match value {
            Value::Number(number) if is_kept(number) => {
                let style = self.style(&number.look, number.look.places);
                let _ = write!(
                    out,
                    "<c r=\"{at}\" s=\"{style}\"><v>{}</v></c>",
                    number.value
                );
            }
            Value::Bool(value) => {
                let value = u8::from(*value);
                let _ = write!(out, "<c r=\"{at}\" t=\"b\"><v>{value}</v></c>");
            }
            _ if raw.contains('\n') => self.text(out, at, LINES, raw),
            _ => self.text(out, at, PLAIN, raw),
        }
    }

    fn formula(
        &mut self,
        out: &mut String,
        col: usize,
        at: &str,
        value: &Value,
        formula: &str,
        array: bool,
    ) {
        let shown = value.show();
        self.seen(col, &shown);
        let (style, kind, result) = match value {
            Value::Number(number) => {
                let places = decimals(&shown, &number.look);
                let style = self.style(&number.look, places);
                (style, "", number.value.to_string())
            }
            Value::Bool(value) => (PLAIN, " t=\"b\"", u8::from(*value).to_string()),
            Value::Fault(fault) => (PLAIN, " t=\"e\"", excel_fault(*fault).to_owned()),
            Value::Nothing | Value::Text(_) => {
                let text = without_codes(&shown);
                (PLAIN, " t=\"str\"", escaped(&text).into_owned())
            }
        };
        let array = if array {
            format!(" t=\"array\" ref=\"{at}\"")
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "<c r=\"{at}\" s=\"{style}\"{kind}><f{array}>{}</f><v>{result}</v></c>",
            escaped(formula)
        );
    }

    /// The style that writes numbers like `look`, with this many decimals.
    fn style(&mut self, look: &Look, places: usize) -> Style {
        let format = number_format(look, places);
        if format == "General" {
            return PLAIN;
        }
        let known = self.formats.iter().position(|known| *known == format);
        NUMBERS
            + known.unwrap_or_else(|| {
                self.formats.push(format);
                self.formats.len() - 1
            })
    }

    fn styles(&self) -> String {
        let mut formats = String::new();
        let mut cells = String::new();
        for (ix, format) in self.formats.iter().enumerate() {
            let id = OWN_FORMATS + ix;
            let format = escaped(format);
            let _ = write!(
                formats,
                "<numFmt numFmtId=\"{id}\" formatCode=\"{format}\"/>"
            );
            let _ = write!(
                cells,
                "<xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" \
                 applyNumberFormat=\"1\"/>"
            );
        }
        if !formats.is_empty() {
            formats = format!(
                "<numFmts count=\"{}\">{formats}</numFmts>",
                self.formats.len()
            );
        }
        let font = "<sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/>";
        format!(
            "<styleSheet xmlns=\"{MAIN}\">{formats}\
             <fonts count=\"2\"><font>{font}</font><font><b/>{font}</font></fonts>\
             <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill>\
             <fill><patternFill patternType=\"gray125\"/></fill></fills>\
             <borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border>\
             <border><left/><right/><top/><bottom style=\"thin\"><color rgb=\"FFBFBFBF\"/></bottom>\
             <diagonal/></border></borders>\
             <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/>\
             </cellStyleXfs><cellXfs count=\"{}\">\
             <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
             <xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"1\" xfId=\"0\" \
             applyFont=\"1\" applyBorder=\"1\"/>\
             <xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" \
             applyAlignment=\"1\"><alignment vertical=\"top\" wrapText=\"1\"/></xf>{cells}</cellXfs>\
             <cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/>\
             </cellStyles></styleSheet>",
            self.formats.len() + NUMBERS
        )
    }
}

/// Whether Excel keeps the number as one: it knows no day before 1900.
fn is_kept(number: &Number) -> bool {
    !number.look.is_date() || number.value >= FIRST_DAY
}

/// Excel reads `_x000A_` in a text as the character of that number.
fn without_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        let code = |rest: &str| {
            let digits = rest.get(2..6).filter(|_| rest.starts_with("_x"));
            digits.is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
                && rest.as_bytes().get(6) == Some(&b'_')
        };
        out.push_str(if c == '_' && code(&text[at..]) {
            "_x005F"
        } else {
            ""
        });
        out.push(c);
    }
    out
}

/// How many decimals `shown` has.
fn decimals(shown: &str, look: &Look) -> usize {
    let point = if look.comma { ',' } else { '.' };
    shown.rsplit_once(point).map_or(0, |(_, after)| {
        after.chars().take_while(char::is_ascii_digit).count()
    })
}

fn number_format(look: &Look, places: usize) -> String {
    let digits = || {
        let whole = if look.group.is_some() { "#,##0" } else { "0" };
        match places {
            0 => whole.to_owned(),
            places => format!("{whole}.{}", "0".repeat(places)),
        }
    };
    match &look.kind {
        Kind::Plain if look.group.is_none() && places == 0 => "General".to_owned(),
        Kind::Plain => digits(),
        Kind::Percent => digits() + "%",
        Kind::Money { before, after } => {
            let quoted = |text: &str| match text {
                "" => String::new(),
                text => format!("\"{}\"", text.replace('"', "")),
            };
            format!("{}{}{}", quoted(before), digits(), quoted(after))
        }
        Kind::Date(date) => date_format(*date),
    }
}

fn date_format(date: DateLook) -> String {
    let (day, month) = if date.padded {
        ("dd", "mm")
    } else {
        ("d", "m")
    };
    let parts = match date.order {
        Order::YearFirst => ["yyyy", month, day],
        Order::DayFirst => [day, month, "yyyy"],
        Order::MonthFirst => [month, day, "yyyy"],
    };
    parts.join(&format!("\\{}", date.between))
}

fn excel_fault(fault: Fault) -> &'static str {
    match fault {
        // Excel has no such signs.
        Fault::Unread | Fault::Circle => Fault::Value.sign(),
        fault => fault.sign(),
    }
}

/// `raw` as Excel writes a formula, and whether it is one of those Excel works out cell by cell
/// only when told so. `None` for one it could not read: it refuses the whole file then.
fn excel_formula(raw: &str) -> Option<(String, bool)> {
    if !formula::is_formula(raw) {
        return None;
    }
    let expr = formula::read(raw).ok()?;
    let mut out = String::new();
    written(&expr, &mut out)?;
    Some((out, is_array(&expr, true)))
}

/// How tightly an expression holds together, as far as brackets go.
fn hold(expr: &Expr) -> u8 {
    match expr {
        Expr::Operate(operator, ..) => match operator {
            Operator::Join => 2,
            Operator::Add | Operator::Subtract => 3,
            Operator::Multiply | Operator::Divide => 4,
            Operator::Power => 5,
            _ => 1,
        },
        Expr::Negate(_) => 6,
        Expr::Percent(_) => 7,
        Expr::Number(value) if *value < 0.0 => 6,
        _ => 8,
    }
}

fn written(expr: &Expr, out: &mut String) -> Option<()> {
    match expr {
        Expr::Number(value) => {
            let _ = write!(out, "{value}");
        }
        Expr::Text(text) => {
            let _ = write!(out, "\"{}\"", text.replace('"', "\"\""));
        }
        Expr::Bool(value) => out.push_str(if *value { "TRUE" } else { "FALSE" }),
        Expr::Fault(fault) => out.push_str(excel_fault(*fault)),
        Expr::Nothing => {}
        Expr::Cells(cells) => {
            let area = cells.area(1);
            if area.to.row >= MOST_ROWS || area.to.col >= MOST_COLUMNS {
                return None;
            }
            out.push_str(&cells.write());
        }
        Expr::Negate(inner) => {
            out.push('-');
            held(inner, hold(expr), out)?;
        }
        Expr::Percent(inner) => {
            held(inner, hold(expr), out)?;
            out.push('%');
        }
        Expr::Operate(operator, left, right) => {
            held(left, hold(expr), out)?;
            out.push_str(match operator {
                Operator::Add => "+",
                Operator::Subtract => "-",
                Operator::Multiply => "*",
                Operator::Divide => "/",
                Operator::Power => "^",
                Operator::Join => "&",
                Operator::Equal => "=",
                Operator::NotEqual => "<>",
                Operator::Less => "<",
                Operator::LessOrEqual => "<=",
                Operator::Greater => ">",
                Operator::GreaterOrEqual => ">=",
            });
            held(right, hold(expr) + 1, out)?;
        }
        Expr::Call(function, arguments) => called(function.name(), arguments, out)?,
    }
    Some(())
}

/// `expr`, in brackets when it holds together less than `least`.
fn held(expr: &Expr, least: u8, out: &mut String) -> Option<()> {
    if hold(expr) >= least {
        return written(expr, out);
    }
    out.push('(');
    written(expr, out)?;
    out.push(')');
    Some(())
}

fn called(name: &str, arguments: &[Expr], out: &mut String) -> Option<()> {
    let (least, most) = arguments_of(name);
    if !(least..=most).contains(&arguments.len()) {
        return None;
    }
    // Google Sheets has these. In Excel the look of the cell does the same.
    if matches!(name, "TO_DATE" | "TO_PERCENT") {
        return held(&arguments[0], u8::MAX, out);
    }
    // Those that came after 2007 are kept under a longer name.
    if matches!(
        name,
        "CONCAT"
            | "DAYS"
            | "IFNA"
            | "IFS"
            | "MAXIFS"
            | "MINIFS"
            | "SWITCH"
            | "TEXTJOIN"
            | "XLOOKUP"
    ) {
        out.push_str("_xlfn.");
    }
    out.push_str(name);
    out.push('(');
    for (ix, argument) in arguments.iter().enumerate() {
        if ix > 0 {
            out.push(',');
        }
        written(argument, out)?;
    }
    // These may be left out here, but not in Excel.
    match (name, arguments.len()) {
        ("ROUND" | "ROUNDDOWN" | "ROUNDUP", 1) => out.push_str(",0"),
        ("CEILING" | "FLOOR", 1) => out.push_str(",1"),
        _ => {}
    }
    out.push(')');
    Some(())
}

/// The fewest and the most arguments a function takes. Excel refuses a file with a formula that
/// has others.
fn arguments_of(name: &str) -> (usize, usize) {
    const MANY: usize = 255;
    match name {
        "NOW" | "PI" | "TODAY" => (0, 0),
        "ABS" | "COUNTBLANK" | "DAY" | "INT" | "ISBLANK" | "ISERROR" | "ISNUMBER" | "ISTEXT"
        | "LEN" | "LN" | "LOG10" | "LOWER" | "MONTH" | "NOT" | "PROPER" | "SQRT" | "TO_DATE"
        | "TO_PERCENT" | "TRIM" | "UPPER" | "VALUE" | "YEAR" => (1, 1),
        "CEILING" | "FLOOR" | "LEFT" | "LOG" | "RIGHT" | "ROUND" | "ROUNDDOWN" | "ROUNDUP"
        | "WEEKDAY" => (1, 2),
        "COUNTIF" | "DAYS" | "EDATE" | "EOMONTH" | "IFERROR" | "IFNA" | "LARGE" | "MOD"
        | "POWER" | "SMALL" | "TEXT" => (2, 2),
        "AVERAGEIF" | "FIND" | "MATCH" | "RANK" | "SEARCH" | "SUMIF" => (2, 3),
        "IF" => (2, 3),
        "INDEX" => (2, 4),
        "DATE" | "DATEDIF" | "MID" => (3, 3),
        "HLOOKUP" | "SUBSTITUTE" | "VLOOKUP" => (3, 4),
        "PMT" => (3, 5),
        "XLOOKUP" => (3, 6),
        "COUNTIFS" | "IFS" => (2, MANY),
        "AVERAGEIFS" | "MAXIFS" | "MINIFS" | "SUMIFS" | "SWITCH" | "TEXTJOIN" => (3, MANY),
        _ => (1, MANY),
    }
}

/// Whether an area stands where one value belongs. Excel takes one cell of it there unless the
/// formula is marked, but for the plain sums in `SUMPRODUCT`.
fn is_array(expr: &Expr, one: bool) -> bool {
    match expr {
        Expr::Cells(Cells::One(_)) => false,
        Expr::Cells(_) => one,
        Expr::Negate(inner) | Expr::Percent(inner) => is_array(inner, one),
        Expr::Operate(_, a, b) => is_array(a, one) || is_array(b, one),
        Expr::Call(function, arguments) if function.name() == "SUMPRODUCT" => {
            arguments.iter().any(|argument| is_array(argument, false))
        }
        Expr::Call(function, arguments) => {
            let mut arguments = arguments.iter().enumerate();
            arguments.any(|(ix, argument)| {
                let whole = function.takes_cells(ix);
                is_array(argument, !(whole && matches!(argument, Expr::Cells(_))))
            })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::package::part_of;
    use super::*;

    const SHOP: &str = "\
Món,Giá,Số lượng,Tiền,Giảm,Ngày,Mã
Bàn & ghế,1.500.000 ₫,2,=B2*C2,\"12,5%\",23/12/2026,0905123456
\"Hai\ndòng\",45.000 ₫,20,=B3*C3,0%,1/2/2026,_x0041_
Tổng,,,=SUM(D2:D3),=AVERAGE(E2:E3),=MAX(F2:F3),=NOSUCH(1)
";

    fn parts(text: &str) -> [String; 3] {
        let sheet = Sheet::read(text);
        let results = sheet.calculate(Default::default(), 1_000).unwrap();
        let file = workbook(&sheet, &results, "Chi tiêu: 12/2026").unwrap();
        ["worksheets/sheet1.xml", "styles.xml", "sharedStrings.xml"]
            .map(|name| part_of(&file, &format!("xl/{name}")))
    }

    // Failure cases: an amount arrives as a text no one can add up, a phone number loses its
    // zero, a date is off by a day, or Excel mends a file it finds broken.
    #[test]
    fn a_table_arrives_as_numbers_amounts_dates_and_formulas() {
        let [sheet, styles, texts] = parts(SHOP);
        for cell in [
            "<c r=\"B2\" s=\"3\"><v>1500000</v></c>",
            "<c r=\"D2\" s=\"3\"><f>B2*C2</f><v>3000000</v></c>",
            "<c r=\"D4\" s=\"3\"><f>SUM(D2:D3)</f><v>3900000</v></c>",
            "<v>0.125</v>",
            "<v>46379</v>",
            "<f>MAX(F2:F3)</f><v>46379</v>",
        ] {
            assert!(sheet.contains(cell), "{cell}\n{sheet}");
        }
        assert!(sheet.contains("ySplit=\"1\""), "the names stay in sight");
        for format in [
            "#,##0&quot; ₫&quot;",
            "0.0%",
            "dd\\/mm\\/yyyy",
            "d\\/m\\/yyyy",
        ] {
            assert!(
                styles.contains(&format!("formatCode=\"{format}\"")),
                "{styles}"
            );
        }
        for text in [
            "Bàn &amp; ghế",
            "Hai\ndòng",
            "0905123456",
            "_x005F_x0041_",
            "=NOSUCH(1)",
        ] {
            assert!(texts.contains(&format!(">{text}</t>")), "{text}\n{texts}");
        }
        assert!(!parts("a,b\nc,d\n")[0].contains("<f>"));
    }

    #[test]
    fn formulas_are_written_the_way_excel_reads_them() {
        for (ours, excel) in [
            ("=SUMIF(B2:B9;\"Ăn\";C:C)", "SUMIF(B2:B9,\"Ăn\",C:C)"),
            ("=-2^2-(1-(2-3))*4%", "-2^2-(1-(2-3))*4%"),
            ("=(1+2)&\"\"\"\"", "1+2&\"\"\"\""),
            ("=ROUND($A$1)", "ROUND($A$1,0)"),
            (
                "=IFS(A1>1,TO_PERCENT(A1),TRUE,)",
                "_xlfn.IFS(A1>1,(A1),TRUE,)",
            ),
        ] {
            assert_eq!(
                excel_formula(ours),
                Some((excel.to_owned(), false)),
                "{ours}"
            );
        }
        for unknown in ["=IF()", "=NOW(1)", "=1+", "text"] {
            assert_eq!(excel_formula(unknown), None, "{unknown}");
        }
        for (formula, array) in [
            ("=SUMPRODUCT((B2:B9=\"Ăn\")*C2:C9)", false),
            ("=SUMPRODUCT(IF(B2:B9=1,2,3))", true),
            ("=MAX(IF(B2:B9=1,C2:C9))", true),
            ("=SUM(B2:B9)*2", false),
            ("=VLOOKUP(A1,B2:C9,2,FALSE)", false),
        ] {
            assert_eq!(
                excel_formula(formula).map(|f| f.1),
                Some(array),
                "{formula}"
            );
        }
    }

    #[test]
    fn any_name_makes_a_sheet() {
        assert_eq!(sheet_name("'Chi tiêu: 12/2026'"), "Chi tiêu  12 2026");
        assert_eq!(sheet_name("[]"), "Sheet1");
        assert_eq!(sheet_name(&"ệ".repeat(40)).chars().count(), 31);
    }
}
