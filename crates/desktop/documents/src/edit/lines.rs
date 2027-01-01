//! What a line of the text is: its mark, which the file has as a style and not as letters, and
//! the cells of a row.

use std::{borrow::Cow, ops::Range};

/// What stands before a line because of how its paragraph looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    None,
    /// A heading, from 1.
    Heading(usize),
    /// A list item: how far in, and whether it counts.
    Item(usize, bool),
}

/// Names the lines after it on a slide.
pub(super) const NOTES: &str = "[Notes]";

const BULLETS: &str = "•▪➢–-*·◦‣✓✔□■●○";

/// The mark of a line, and where the text after it begins.
pub(super) fn mark_of(line: &str) -> (Mark, usize) {
    let within = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[within..];
    let sharps = rest.len() - rest.trim_start_matches('#').len();
    if (1..=9).contains(&sharps) && rest[sharps..].starts_with(' ') {
        return (Mark::Heading(sharps), within + sharps + 1);
    }
    let Some(space) = rest.find(' ') else {
        return (Mark::None, 0);
    };
    let word = &rest[..space];
    let at = within + space + 1;
    let mut letters = word.chars();
    if let (Some(only), None) = (letters.next(), letters.next())
        && BULLETS.contains(only)
    {
        return (Mark::Item(within / 2, false), at);
    }
    let counts = word.strip_suffix(['.', ')']).is_some_and(|number| {
        number.split('.').all(|step| {
            let digits = (1..=3).contains(&step.len()) && is_number(step);
            digits || is_letter_count(step)
        })
    });
    if counts {
        (Mark::Item(within / 2, true), at)
    } else {
        (Mark::None, 0)
    }
}

fn is_number(word: &str) -> bool {
    word.bytes().all(|letter| letter.is_ascii_digit())
}

/// `b` or `iv`, as lists count.
fn is_letter_count(word: &str) -> bool {
    let one = word.len() == 1 && word.bytes().all(|b| b.is_ascii_alphabetic());
    let roman = |b: u8| b"ivxlcIVXLC".contains(&b);
    one || (!word.is_empty() && word.len() <= 6 && word.bytes().all(roman))
}

/// How much of `line` is `mark` with another count in it, such as `4. ` for `3. `.
pub(super) fn same_mark(mark: &str, line: &str) -> Option<usize> {
    let (mut mark, mut rest) = (mark, line);
    let run = |text: &str| {
        let is_word = |b: &u8| b.is_ascii_alphanumeric();
        text.bytes().take_while(is_word).count()
    };
    while let Some(letter) = mark.chars().next() {
        let (own, other) = (run(mark), run(rest));
        if own > 0 && other > 0 {
            let (a, b) = (&mark[..own], &rest[..other]);
            let counts = |same: fn(&str) -> bool| same(a) && same(b);
            if a != b && !counts(is_number) && !counts(is_letter_count) {
                return None;
            }
            (mark, rest) = (&mark[own..], &rest[other..]);
        } else {
            rest = rest.strip_prefix(letter)?;
            mark = &mark[letter.len_utf8()..];
        }
    }
    Some(line.len() - rest.len())
}

pub(super) fn is_row(line: &str) -> bool {
    let line = line.trim();
    line.len() > 1 && line.starts_with('|') && line.ends_with('|') && !line.ends_with("\\|")
}

/// The line under the head of a table.
fn is_rule(line: &str) -> bool {
    is_row(line)
        && cells(line).iter().all(|cell| {
            let cell = line[cell.clone()].trim_matches(':');
            cell.len() > 2 && cell.bytes().all(|b| b == b'-')
        })
}

/// Where the cells of a row are, without the white space around them.
pub(super) fn cells(line: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = None;
    let mut escaped = false;
    for (at, letter) in line.char_indices() {
        if letter == '|' && !escaped {
            if let Some(from) = from {
                let inside: &str = &line[from..at];
                let start = from + (inside.len() - inside.trim_start().len());
                found.push(start..(start + inside.trim().len()));
            }
            from = Some(at + 1);
        }
        escaped = letter == '\\' && !escaped;
    }
    found
}

/// A line of a text that says something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Line {
    pub at: Range<usize>,
    /// It is the first row of a table.
    pub heads: bool,
}

/// The lines that say something. A gap, or the rule in a table, is only how the text is laid out.
pub(super) fn lines_of(text: &str) -> Vec<Line> {
    let mut found: Vec<Line> = Vec::new();
    // A rule whose row above it was taken away makes the next one the first.
    let mut heads = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if is_rule(line) {
            match found
                .last_mut()
                .filter(|last| is_row(&text[last.at.clone()]))
            {
                Some(last) => last.heads = true,
                None => heads = true,
            }
        } else if !line.trim().is_empty() {
            found.push(Line {
                at: start..start + line.len(),
                heads: std::mem::take(&mut heads) && is_row(line),
            });
        }
    }
    found
}

/// A line as it is compared: rows are written with more or less room in them, and the only
/// cell of a table is read as a frame around its text.
pub(super) fn key(line: &str) -> Cow<'_, str> {
    if is_row(line) {
        let cells = cells(line);
        if let [only] = cells.as_slice() {
            return line[only.clone()].into();
        }
        let cells: Vec<_> = cells.iter().map(|cell| &line[cell.clone()]).collect();
        format!("|{}|", cells.join("|")).into()
    } else {
        line.trim_end().into()
    }
}

/// The first line of `asked` that `now` does not say, or the other way round. A list counts
/// itself, whatever number was asked for.
pub(super) fn difference(now: &str, asked: &str) -> Option<String> {
    let (mut now, mut asked) = (compared(now), compared(asked));
    loop {
        match (now.next(), asked.next()) {
            (None, None) => return None,
            (Some(a), Some(b)) if is_same(&a, &b) => {}
            (_, Some(line)) | (Some(line), None) => return Some(line.into_owned()),
        }
    }
}

fn compared(text: &str) -> impl Iterator<Item = Cow<'_, str>> {
    let lines: Vec<_> = lines_of(text)
        .into_iter()
        .map(|line| &text[line.at])
        .collect();
    // Without notes nothing names them.
    let names_nothing = |at: usize| {
        let next = lines.get(at + 1);
        lines[at] == NOTES && next.is_none_or(|next| next.starts_with("--- Slide "))
    };
    let kept = (0..lines.len()).filter(|at| !names_nothing(*at));
    let kept: Vec<_> = kept.map(|at| key(lines[at])).collect();
    kept.into_iter()
}

/// Whether two lines say the same but for their mark.
fn is_same(now: &str, asked: &str) -> bool {
    if now == asked {
        return true;
    }
    let bare = |line: &str| {
        let (mark, at) = mark_of(line);
        match mark {
            Mark::Heading(level) => (level, at + mark_of(&line[at..]).1),
            _ => (0, at.max(line.len() - line.trim_start().len())),
        }
    };
    let ((level, a), (other, b)) = (bare(now), bare(asked));
    if level == other && now[a..] == asked[b..] {
        return true;
    }
    // A count with words of its own, such as `Điều 3. `.
    let same = now.chars().zip(asked.chars()).take_while(|(a, b)| a == b);
    let same: usize = same.map(|(letter, _)| letter.len_utf8()).sum();
    let begin = now[..same].rfind(' ').map_or(0, |space| space + 1);
    now[begin..].find(' ').is_some_and(|end| {
        let end = begin + end + 1;
        let mark = &now[begin..end];
        end <= 40
            && mark.trim_end().ends_with(['.', ')', ':'])
            && same_mark(mark, &asked[begin..])
                .is_some_and(|count| now[end..] == asked[begin + count..])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_of_distinguishes_heading_and_list_prefixes_from_plain_text() {
        assert_eq!(mark_of("## Giá"), (Mark::Heading(2), 3));
        assert_eq!(mark_of("  - Giao"), (Mark::Item(1, false), 4));
        assert_eq!(mark_of("1.2. Giao"), (Mark::Item(0, true), 5));
        assert_eq!(mark_of("iv) Giao"), (Mark::Item(0, true), 4));
        for plain in ["Giá: 5", "2026 là năm", "TP. Hồ Chí Minh", "#1", "Ông. A"] {
            assert_eq!(mark_of(plain), (Mark::None, 0), "{plain}");
        }
        assert_eq!(same_mark("3. ", "12. Giao"), Some(4));
        let count = "Điều 3. ".len();
        assert_eq!(same_mark("Điều 1. ", "Điều 3. Giao"), Some(count));
        assert_eq!(same_mark("a) ", "b) Giao"), Some(3));
        assert_eq!(same_mark("3. ", "• Giao"), None);
    }

    #[test]
    fn table_row_key_normalizes_whitespace_and_skips_separator_rows() {
        assert_eq!(key("| a |  | b \\| c |"), "|a||b \\| c|");
        assert_eq!(key("|a||b \\| c|"), "|a||b \\| c|");
        let lines = lines_of("x\n\n| a |\n| :---: |\n| - |\r\n");
        let lines: Vec<_> = lines.iter().map(|l| (l.at.clone(), l.heads)).collect();
        assert_eq!(lines, [(0..1, false), (3..8, true), (19..24, false)]);
    }

    // Failure case: a wrong number in the text passes for a list that counted on.
    #[test]
    fn difference_allows_list_marker_changes_and_rejects_text_diffs() {
        for (now, asked) in [
            ("1. A\n\n2. B", "1. A\n5. B"),
            ("Điều 2. B", "Điều 5. B"),
            ("## 1.3. B", "## B"),
            ("  • A", "- A"),
        ] {
            assert_eq!(difference(now, asked), None, "{now}");
        }
        for (now, asked, line) in [
            ("Trả 200 ngày", "Trả 300 ngày", "Trả 300 ngày"),
            ("A", "A\nB", "B"),
            ("A\nB", "A", "B"),
            ("1. A 5", "2. A 6", "2. A 6"),
            ("# A", "## A", "## A"),
        ] {
            assert_eq!(difference(now, asked).as_deref(), Some(line), "{now}");
        }
    }
}
