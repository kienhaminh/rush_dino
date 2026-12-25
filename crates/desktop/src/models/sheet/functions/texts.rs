//! Texts, what a value is, and the choice between several.

use std::ops::Range;

use super::lists::{counted, looked_for, lookup_mode};
use super::*;

pub(super) const TEXTS: &[(&str, One)] = &[
    ("CHAR", |w, a| {
        let code = number(w, a, 0)?.value;
        let letter = match code as u32 {
            code @ 128..=159 => LETTERS[code as usize - 128],
            code @ 1..=255 => char::from_u32(code).ok_or(Fault::Value)?,
            _ => return Err(Fault::Value),
        };
        Ok(Value::text(letter.to_string()))
    }),
    ("CHOOSE", |w, a| {
        let which = count(w, a, 0)?;
        if which == 0 {
            return Err(Fault::Value);
        }
        Ok(w.value(a.get(which).ok_or(Fault::Value)?))
    }),
    ("CLEAN", |w, a| {
        let text = text(w, a, 0)?;
        Ok(Value::text(
            text.chars().filter(|c| *c >= ' ').collect::<String>(),
        ))
    }),
    ("CODE", |w, a| {
        let letter = text(w, a, 0)?.chars().next().ok_or(Fault::Value)?;
        Ok(whole(
            match LETTERS.iter().position(|other| *other == letter) {
                Some(at) => at + 128,
                None if (letter as u32) < 256 => letter as usize,
                // Spreadsheets see a question mark in any other.
                None => '?' as usize,
            },
        ))
    }),
    ("COLUMNS", |w, a| counted(w, a, true)),
    ("EXACT", |w, a| {
        Ok(Value::Bool(text(w, a, 0)? == text(w, a, 1)?))
    }),
    ("HYPERLINK", |w, a| {
        Ok(w.value(a.get(1).unwrap_or(argument(a, 0)?)))
    }),
    ("ISERR", |w, a| {
        let value = w.value(argument(a, 0)?);
        let is_other = value != Value::Fault(Fault::Missing);
        Ok(Value::Bool(matches!(value, Value::Fault(_)) && is_other))
    }),
    ("ISEVEN", |w, a| {
        Ok(Value::Bool(number(w, a, 0)?.value.trunc() % 2.0 == 0.0))
    }),
    ("ISLOGICAL", |w, a| {
        Ok(Value::Bool(matches!(
            w.value(argument(a, 0)?),
            Value::Bool(_)
        )))
    }),
    ("ISNA", |w, a| {
        Ok(Value::Bool(
            w.value(argument(a, 0)?) == Value::Fault(Fault::Missing),
        ))
    }),
    ("ISNONTEXT", |w, a| {
        Ok(Value::Bool(!matches!(
            w.value(argument(a, 0)?),
            Value::Text(_)
        )))
    }),
    ("ISODD", |w, a| {
        Ok(Value::Bool(number(w, a, 0)?.value.trunc() % 2.0 != 0.0))
    }),
    ("LOOKUP", |w, a| {
        let wanted = one(w, a, 0)?;
        let among = looked_through(w, a, 1)?;
        let (height, width) = among.size();
        let at = |ix: usize| match among.size() {
            (_, 1) => among.at(w, ix, 0),
            _ => among.at(w, 0, ix),
        };
        if height == 1 || width == 1 {
            let at_ix = position(&wanted, among.values(w), 1.0)?;
            if a.len() < 3 {
                return Ok(at(at_ix).clone());
            }
            let results = w.grid(a, 2)?;
            let found = results.values(w).nth(at_ix).cloned();
            return found.ok_or(Fault::Missing);
        }
        // Through the longer side of a table, for what is at its other end.
        if width > height {
            let at = position(&wanted, (0..width).map(|col| among.at(w, 0, col)), 1.0)?;
            Ok(among.at(w, height - 1, at).clone())
        } else {
            let at = position(&wanted, (0..height).map(|row| among.at(w, row, 0)), 1.0)?;
            Ok(among.at(w, at, width - 1).clone())
        }
    }),
    ("N", |w, a| {
        Ok(match w.value(argument(a, 0)?) {
            Value::Text(_) => Value::number(0.0),
            other => Value::Number(other.as_number()?),
        })
    }),
    ("NA", |_, _| Err(Fault::Missing)),
    ("REPLACE", |w, a| {
        let text = text(w, a, 0)?;
        let start = count(w, a, 1)?.checked_sub(1).ok_or(Fault::Value)?;
        let end = start.saturating_add(count(w, a, 2)?);
        let letters = || text.chars().enumerate();
        let before = letters().filter(|(ix, _)| *ix < start).map(|(_, c)| c);
        let after = letters().filter(|(ix, _)| *ix >= end).map(|(_, c)| c);
        let new = self::text(w, a, 3)?;
        Ok(Value::text(
            before.chain(new.chars()).chain(after).collect::<String>(),
        ))
    }),
    ("REPT", |w, a| {
        let (text, times) = (text(w, a, 0)?, count(w, a, 1)?);
        // The most a cell holds.
        if text.len().saturating_mul(times) > 32_767 {
            return Err(Fault::Value);
        }
        Ok(Value::text(text.repeat(times)))
    }),
    ("ROWS", |w, a| counted(w, a, false)),
    ("T", |w, a| {
        Ok(match w.value(argument(a, 0)?) {
            text @ (Value::Text(_) | Value::Fault(_)) => text,
            _ => Value::text(""),
        })
    }),
    ("TEXTAFTER", |w, a| beside_mark(w, a, true)),
    ("TEXTBEFORE", |w, a| beside_mark(w, a, false)),
    ("UNICHAR", |w, a| {
        let letter = char::from_u32(count(w, a, 0)? as u32);
        let letter = letter
            .filter(|letter| *letter != '\0')
            .ok_or(Fault::Value)?;
        Ok(Value::text(letter.to_string()))
    }),
    ("UNICODE", |w, a| {
        let letter = text(w, a, 0)?.chars().next().ok_or(Fault::Value)?;
        Ok(whole(letter as usize))
    }),
    ("XMATCH", |w, a| {
        let wanted = one(w, a, 0)?;
        let among = looked_through(w, a, 1)?;
        let (how, way) = (lookup_mode(w, a, 2, 0.0)?, lookup_mode(w, a, 3, 1.0)?);
        looked_for(w, &wanted, &among, how, way).map(|at| whole(at + 1))
    }),
    ("XOR", |w, a| {
        let all = truths(w, a)?;
        Ok(Value::Bool(all.iter().filter(|b| **b).count() % 2 == 1))
    }),
];

/// The letters 128 to 159 of the set `CHAR` counts in, Windows-1252.
const LETTERS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Where any of `marks` stands in `text`, from the start.
fn marked(text: &str, marks: &[String], any_case: bool) -> Vec<Range<usize>> {
    let same = |a: char, b: char| a == b || any_case && a.to_lowercase().eq(b.to_lowercase());
    // How far a mark goes that stands at the start of `rest`.
    let length = |rest: &str, mark: &String| {
        let mut letters = rest.char_indices();
        for wanted in mark.chars() {
            letters.next().filter(|(_, letter)| same(*letter, wanted))?;
        }
        Some(letters.offset())
    };
    let mut found = Vec::new();
    let mut from = 0;
    for (at, _) in text.char_indices() {
        let lengths = marks.iter().filter_map(|mark| length(&text[at..], mark));
        if at >= from
            && let Some(length) = lengths.max()
        {
            from = at + length;
            found.push(at..from);
        }
    }
    found
}

/// The parts of `text` between `marks`.
pub(super) fn split<'a>(text: &'a str, marks: &[String], any_case: bool) -> Vec<&'a str> {
    let mut from = 0;
    let mut parts = Vec::new();
    for mark in marked(text, marks, any_case) {
        parts.push(&text[from..mark.start]);
        from = mark.end;
    }
    parts.push(&text[from..]);
    parts
}

/// The text before or after a mark, or the second, or the last one of them.
fn beside_mark(work: &Work, arguments: &[Expr], after: bool) -> Answer {
    let text = text(work, arguments, 0)?;
    let marks = work.many(argument(arguments, 1)?).values;
    let marks = marks
        .iter()
        .map(Value::as_text)
        .collect::<Result<Vec<_>, _>>()?;
    let which = optional(work, arguments, 2, 1.0)?.trunc();
    if which == 0.0 {
        return Err(Fault::Value);
    }
    let any_case = optional(work, arguments, 3, 0.0)? != 0.0;
    let ends_count = optional(work, arguments, 4, 0.0)? != 0.0;
    let is_first = which > 0.0;
    let end = if is_first { text.len() } else { 0 };
    let mut found = if marks.iter().any(String::is_empty) {
        // Nothing stands right where one starts to look.
        std::iter::repeat_n(text.len() - end..text.len() - end, 1).collect()
    } else {
        marked(&text, &marks, any_case)
    };
    if !is_first {
        found.reverse();
    }
    if ends_count {
        found.push(end..end);
    }
    match found.get(which.abs() as usize - 1) {
        Some(mark) if after => Ok(Value::text(&text[mark.end..])),
        Some(mark) => Ok(Value::text(&text[..mark.start])),
        None => arguments
            .get(5)
            .map(|expr| work.value(expr))
            .ok_or(Fault::Missing),
    }
}
