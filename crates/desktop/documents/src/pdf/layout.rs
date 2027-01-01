//! Puts the letters of a page back into lines. A PDF only says where each letter stands, in any
//! order it likes: words, lines, columns and the cells of a table are found from the gaps.
//! All sizes are in points, from the top left.

use hayro_interpret::kurbo::{Point, Rect, Vec2};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// A gap this wide, in letter sizes, is a space between words.
const SPACE: f64 = 0.17;
/// A gap wider than this ends a piece of text: what follows is another column or cell.
const APART: f64 = 1.1;
/// A page with more lines than this is not looked through for columns.
const MAX_ROWS: usize = 600;

/// A letter where it is drawn.
#[derive(Debug, Clone)]
pub(super) struct Letter {
    pub at: Point,
    /// Where the next letter would start.
    pub end: Point,
    pub size: f64,
    /// Of a text that runs down the page letter by letter.
    pub upright: bool,
    pub text: String,
}

impl Letter {
    pub(crate) fn is_space(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// A line drawn from side to side, as between the rows of a table.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rule {
    from: f64,
    to: f64,
    y: f64,
}

impl Rule {
    /// The rules in a shape with these bounds: a thin one is a line, a stroked box has two.
    pub(crate) fn of(bounds: Rect, stroked: bool) -> impl Iterator<Item = Self> {
        let rule = move |y| Self {
            from: bounds.x0,
            to: bounds.x1,
            y,
        };
        let wide = bounds.width() > 6.0;
        let thin = bounds.height() <= 2.0;
        let first = (wide && (thin || stroked)).then(|| rule(bounds.y0));
        let second = (wide && !thin && stroked).then(|| rule(bounds.y1));
        first.into_iter().chain(second)
    }
}

/// Letters drawn one after the other on one line.
#[derive(Debug, Clone)]
struct Piece {
    from: f64,
    to: f64,
    y: f64,
    size: f64,
    text: String,
    /// A space was drawn after it.
    open: bool,
}

/// Which way a line of text runs across the page, in quarter turns.
fn turn(letter: &Letter) -> Option<usize> {
    let along = letter.end - letter.at;
    if letter.upright {
        return None;
    }
    if along.hypot() < 1e-6 {
        return Some(0);
    }
    let quarters = along.atan2() / std::f64::consts::FRAC_PI_2;
    let nearest = quarters.round();
    ((quarters - nearest).abs() < 0.1).then_some(nearest.rem_euclid(4.0) as usize)
}

/// Turns a point so that text of this turn runs to the right.
fn turned(point: Point, turn: usize) -> Point {
    match turn {
        1 => Point::new(point.y, -point.x),
        2 => Point::new(-point.x, -point.y),
        3 => Point::new(-point.y, point.x),
        _ => point,
    }
}

/// The page as text, a line a row. Cells beside each other have a tab between them.
pub(super) fn text(letters: Vec<Letter>, rules: &[Rule]) -> String {
    let mut ways: [Vec<Piece>; 4] = Default::default();
    // Text that runs askew or down, such as a watermark: in the order it is drawn.
    let mut other = String::new();
    let mut last: Option<Vec2> = None;
    for letter in letters {
        let Some(turn) = turn(&letter) else {
            let at = letter.at.to_vec2();
            if last.is_some_and(|last| (at - last).hypot() > 2.5 * letter.size) {
                other.push(' ');
            }
            last = Some(at);
            other.push_str(&letter.text);
            continue;
        };
        add(&mut ways[turn], &letter, turn);
    }
    let mut out = String::new();
    // Most pages have one way of running; a page laid on its side comes first if it has more.
    let mut order = [0, 1, 2, 3];
    order.sort_by_key(|way| {
        std::cmp::Reverse(ways[*way].iter().map(|p| p.text.len()).sum::<usize>())
    });
    for way in order {
        let mut pieces = std::mem::take(&mut ways[way]);
        pieces.retain(|piece| !piece.text.trim().is_empty());
        without_doubles(&mut pieces);
        if pieces.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let rules = if way == 0 { rules } else { &[] };
        write(rows(pieces), rules, &mut out);
    }
    let other = other.split_whitespace().collect::<Vec<_>>().join(" ");
    if !other.is_empty() {
        out.push_str(&other);
    }
    clean(&out)
}

/// Joins a letter to the piece before it, or starts another.
fn add(pieces: &mut Vec<Piece>, letter: &Letter, turn: usize) {
    let (at, end) = (turned(letter.at, turn), turned(letter.end, turn));
    let size = letter.size.max(0.1);
    if let Some(piece) = pieces.last_mut() {
        let gap = at.x - piece.to;
        let mark = letter.text.chars().all(is_combining_mark);
        let same_line = (at.y - piece.y).abs() <= 0.1 * size.max(piece.size);
        let near = gap > -0.5 * size && gap < size * if piece.open { APART + 0.4 } else { APART };
        if same_line && letter.is_space() {
            piece.open = true;
            return;
        }
        if mark && (at.y - piece.y).abs() <= size && gap.abs() <= 1.5 * size {
            piece.text.push_str(&letter.text);
            return;
        }
        // The same letter again a hair beside: how some programs make text bold.
        let doubled = same_line
            && !piece.open
            && gap < 0.0
            && (end.x - piece.to).abs() < 0.1 * size
            && piece.text.ends_with(&letter.text);
        if doubled {
            return;
        }
        if same_line && near && (size - piece.size).abs() < 0.25 * size {
            if (piece.open || gap > SPACE * size) && !piece.text.is_empty() {
                piece.text.push(' ');
            }
            piece.open = false;
            piece.text.push_str(&letter.text);
            piece.to = piece.to.max(end.x);
            return;
        }
    }
    if letter.is_space() {
        return;
    }
    pieces.push(Piece {
        from: at.x,
        to: end.x.max(at.x),
        y: at.y,
        size,
        text: letter.text.clone(),
        open: false,
    });
}

/// Leaves out a text drawn over itself, a hair beside, to make it bold or give it a shadow.
fn without_doubles(pieces: &mut Vec<Piece>) {
    let mut seen: std::collections::HashMap<String, Vec<(f64, f64)>> = Default::default();
    pieces.retain(|piece| {
        let places = seen.entry(piece.text.clone()).or_default();
        let near = 0.2 * piece.size;
        let double = places
            .iter()
            .any(|(x, y)| (x - piece.from).abs() < near && (y - piece.y).abs() < near);
        places.push((piece.from, piece.y));
        !double
    });
}

/// Pieces on one line, from left to right.
type Row = Vec<Piece>;

fn rows(mut pieces: Vec<Piece>) -> Vec<Row> {
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<Row> = Vec::new();
    // The largest text of a row is what its line stands on; a raised "2" belongs to it.
    let mut line = (0.0_f64, 0.0_f64);
    for piece in pieces {
        match rows.last_mut() {
            Some(row) if piece.y - line.0 <= 0.45 * line.1.max(piece.size) => {
                if piece.size > line.1 {
                    line = (piece.y, piece.size);
                }
                row.push(piece);
            }
            _ => {
                line = (piece.y, piece.size);
                rows.push(vec![piece]);
            }
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    rows
}

/// Writes the rows from top to bottom, but columns of running text one after the other.
fn write(rows: Vec<Row>, rules: &[Rule], out: &mut String) {
    let look = rows.len() <= MAX_ROWS;
    let mut before: Option<(f64, f64)> = None;
    let mut rows = rows.into_iter().collect::<std::collections::VecDeque<_>>();
    while !rows.is_empty() {
        let columns = look
            .then(|| columns(rows.make_contiguous(), rules))
            .flatten();
        if let Some((count, gutter)) = columns {
            let block: Vec<Piece> = rows.drain(..count).flatten().collect();
            let (left, right): (Vec<_>, Vec<_>) =
                block.into_iter().partition(|piece| piece.from < gutter);
            for side in [left, right] {
                blank(out);
                write(self::rows(side), rules, out);
            }
            blank(out);
            before = None;
            continue;
        }
        let Some(row) = rows.pop_front() else { break };
        let size = row.iter().map(|piece| piece.size).fold(0.0, f64::max);
        let y = row.iter().map(|piece| piece.y).fold(f64::MIN, f64::max);
        // More room than between two lines of a paragraph.
        if before.is_some_and(|(last, last_size)| y - last > 1.9 * size.max(last_size)) {
            blank(out);
        }
        before = Some((y, size));
        write_row(&row, out);
    }
}

fn blank(out: &mut String) {
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
}

fn write_row(row: &[Piece], out: &mut String) {
    let mut end: Option<&Piece> = None;
    for piece in row {
        if let Some(before) = end {
            let size = piece.size.max(before.size);
            let gap = piece.from - before.to;
            if gap > APART * size {
                out.push('\t');
            } else if before.open || gap > SPACE * piece.size.min(before.size) {
                out.push(' ');
            }
        }
        out.push_str(&piece.text);
        end = Some(piece);
    }
    out.push('\n');
}

/// Whether the first rows are two columns of text side by side: how many rows, and where the
/// gutter between them is.
fn columns(rows: &[Row], rules: &[Rule]) -> Option<(usize, f64)> {
    const LEAST: usize = 4;
    const TRIES: usize = 8;
    let first = rows.first()?;
    let (mut from, mut to) = extent(first);
    // The stretches no row has text in so far, from the left.
    let mut free = vec![(f64::MIN, f64::MAX)];
    // Where they may end: at each larger gap between rows.
    let mut ends = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        for piece in row {
            free = free
                .into_iter()
                .flat_map(|(a, b)| [(a, b.min(piece.from)), (a.max(piece.to), b)])
                .filter(|(a, b)| b - a > 0.0)
                .collect();
            free.dedup();
        }
        let (a, b) = extent(row);
        (from, to) = (from.min(a), to.max(b));
        let size = row.first().map_or(10.0, |piece| piece.size);
        // Before a second column starts there is no gutter yet, only a side with nothing in it.
        free.retain(|(a, b)| b.min(1e6) - a.max(-1e6) > 0.8 * size && (*a > from || *b < to));
        if free.is_empty() {
            break;
        }
        if at + 1 >= LEAST {
            if ends.last().is_some_and(|_| !is_apart(rows, at, 1.9)) {
                ends.pop();
            }
            let inside = free.iter().filter(|(a, b)| *a > from && *b < to);
            ends.push((
                at + 1,
                inside.map(|(a, b)| (a + b) / 2.0).collect::<Vec<_>>(),
            ));
        }
    }
    let (count, gutter) = ends
        .into_iter()
        .rev()
        .take(TRIES)
        .find_map(|(count, middle)| {
            let mut middle = middle.into_iter();
            let gutter = middle.find(|gutter| are_columns(&rows[..count], *gutter, rules))?;
            Some((count, gutter))
        })?;
    Some((alone(&rows[..count], gutter)?, gutter))
}

/// Whether more than `sizes` letter sizes are between a row and the one above it.
fn is_apart(rows: &[Row], at: usize, sizes: f64) -> bool {
    let (above, below) = (&rows[at - 1][0], &rows[at][0]);
    below.y - above.y > sizes * below.size.max(above.size)
}

/// How many of the rows are the columns', without what follows below them on one side, such as
/// a page number. None where such a row comes first.
fn alone(rows: &[Row], gutter: f64) -> Option<usize> {
    const MOST: usize = 3;
    let on = |right: bool| {
        let on = move |row: &Row| row.iter().any(|piece| (piece.from >= gutter) == right);
        Some((rows.iter().position(on)?, rows.iter().rposition(on)?))
    };
    let (left, right) = (on(false)?, on(true)?);
    let begun = left.0.max(right.0);
    if (1..=begun.min(MOST)).any(|at| is_apart(rows, at, 1.9)) {
        return None;
    }
    let ended = left.1.min(right.1) + 1;
    // Of a column that goes on alone, only what is far from the rest.
    let sizes = if rows.len() - ended <= MOST { 1.9 } else { 3.0 };
    let mut tail = ended.max(rows.len().saturating_sub(MOST))..rows.len();
    Some(
        tail.find(|at| is_apart(rows, *at, sizes))
            .unwrap_or(rows.len()),
    )
}

fn extent(row: &[Piece]) -> (f64, f64) {
    row.iter().fold((f64::MAX, f64::MIN), |(from, to), piece| {
        (from.min(piece.from), to.max(piece.to))
    })
}

/// Whether what is left and right of the gutter are texts of their own, and not the cells of a
/// table or the names and values of a form.
fn are_columns(rows: &[Row], gutter: f64, rules: &[Rule]) -> bool {
    let top = rows.first().map_or(0.0, |row| row[0].y - row[0].size);
    let bottom = rows.last().map_or(0.0, |row| row[0].y);
    let crossing = rules
        .iter()
        .filter(|rule| rule.y > top && rule.y < bottom + 2.0)
        .filter(|rule| rule.from <= gutter + 1.0 && rule.to >= gutter - 1.0)
        .count();
    if crossing >= 2 {
        return false;
    }
    let runs = |right: bool| {
        // From where to where each row has text on this side, and how many letters.
        let lines: Vec<(f64, f64, usize)> = rows
            .iter()
            .filter_map(|row| {
                let side = row.iter().filter(|piece| (piece.from >= gutter) == right);
                side.map(|piece| (piece.from, piece.to, piece.text.chars().count()))
                    .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1), a.2 + b.2))
            })
            .collect();
        let from = lines.iter().map(|line| line.0).fold(f64::MAX, f64::min);
        let to = lines.iter().map(|line| line.1).fold(f64::MIN, f64::max);
        // Running text fills most of its lines.
        let filled = lines
            .iter()
            .filter(|(a, b, letters)| *letters >= 18 && b - a > 0.6 * (to - from))
            .count();
        lines.len() >= 3 && filled * 2 >= lines.len()
    };
    runs(false) && runs(true)
}

/// Letters as people type them: marks joined to their letters, ligatures taken apart, and the
/// bullets of symbol fonts as bullets.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.nfc() {
        match letter {
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{ad}' => out.push('-'),
            '\u{a0}' => out.push(' '),
            '\u{e000}'..='\u{f8ff}' => out.push(crate::word::bullet(letter)),
            '\n' | '\t' => out.push(letter),
            letter if letter.is_control() => {}
            letter => out.push(letter),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters half as wide as they are high, from left to right.
    fn typed(text: &str, x: f64, y: f64, size: f64) -> Vec<Letter> {
        let letters = text.chars().enumerate().map(|(at, letter)| {
            let at = Point::new(x + at as f64 * size / 2.0, y);
            Letter {
                at,
                end: at + Vec2::new(size / 2.0, 0.0),
                size,
                upright: false,
                text: letter.to_string(),
            }
        });
        letters.collect()
    }

    fn page(texts: &[(&str, f64, f64)]) -> Vec<Letter> {
        let all = texts
            .iter()
            .flat_map(|(text, x, y)| typed(text, *x, *y, 10.0));
        all.collect()
    }

    // Failure cases: the cells of a row are read as one word or in the order they were drawn,
    // and the name and value of a form are torn apart as two columns.
    #[test]
    fn cells_drawn_in_any_order_come_out_row_by_row() {
        let letters = page(&[
            ("22.000.000", 300.0, 60.0),
            ("Total", 50.0, 60.0),
            ("Desk lamp", 50.0, 30.0),
            ("Name", 50.0, 15.0),
            ("Price", 300.0, 15.0),
            ("1.500.000", 300.0, 30.0),
            ("Chair", 50.0, 45.0),
            ("850.000", 300.0, 45.0),
        ]);
        assert_eq!(
            text(letters, &[]),
            "Name\tPrice\nDesk lamp\t1.500.000\nChair\t850.000\nTotal\t22.000.000"
        );
    }

    // Failure cases: two columns are read across, or the page number under the left one lands
    // between them.
    #[test]
    fn columns_are_read_one_after_the_other() {
        let line = "a line of text of thirty chars";
        let mut texts = vec![(
            "A title over both columns of this page, in one line",
            50.0,
            10.0,
        )];
        for row in 0..6 {
            let y = 40.0 + 12.0 * f64::from(row);
            texts.push((line, 50.0, y));
            texts.push((if row == 0 { "right" } else { line }, 250.0, y));
        }
        texts.push(("Page 7", 50.0, 160.0));
        let found = text(page(&texts), &[]);
        let left = [line; 6].join("\n");
        let right = [&["right"][..], &[line; 5]].concat().join("\n");
        assert_eq!(
            found,
            format!("{}\n\n{left}\n\n{right}\n\nPage 7", texts[0].0)
        );

        // With lines drawn across the gutter it is a table with long cells.
        let rules = [70.0, 90.0].map(|y| Rule::of(Rect::new(50.0, y, 400.0, y + 0.5), false));
        let rules: Vec<_> = rules.into_iter().flatten().collect();
        let found = text(page(&texts), &rules);
        assert!(found.contains(&format!("{line}\t{line}")), "{found}");
    }

    // Failure cases: text made bold by drawing it twice is written twice, a mark drawn after its
    // letter stands alone, and a raised number starts a line.
    #[test]
    fn layout_deduplicates_faux_bold_and_normalizes_combining_marks_and_ligatures() {
        let mut letters = page(&[("Bold", 50.0, 10.0), ("Bold", 50.3, 10.0)]);
        letters.extend(typed("Vie", 50.0, 30.0, 10.0));
        for mark in ["\u{302}", "\u{323}"] {
            let at = Point::new(65.0, 30.0);
            let text = mark.into();
            letters.push(Letter {
                at,
                end: at,
                size: 10.0,
                upright: false,
                text,
            });
        }
        letters.extend(typed("t", 65.0, 30.0, 10.0));
        letters.extend(typed("m", 50.0, 50.0, 10.0));
        letters.extend(typed("2", 55.0, 46.0, 6.0));
        letters.extend(typed("\u{f0b7} \u{fb01}n", 50.0, 70.0, 10.0));
        assert_eq!(text(letters, &[]), "Bold\n\nViệt\n\nm2\n\n• fin");
    }

    #[test]
    fn layout_reads_rotated_vertical_text_in_line_order() {
        let side = |text: &str, x: f64| {
            let letters = typed(text, 0.0, 0.0, 10.0).into_iter();
            letters.map(move |letter| Letter {
                at: Point::new(x, 300.0 - letter.at.x),
                end: Point::new(x, 300.0 - letter.end.x),
                ..letter
            })
        };
        let letters = side("second", 62.0).chain(side("first line", 50.0));
        assert_eq!(text(letters.collect(), &[]), "first line\nsecond");
    }
}
