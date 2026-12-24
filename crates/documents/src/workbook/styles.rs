//! The looks of cells, and new ones for values that need another.

use std::collections::HashMap;

use super::{
    entry::Entry,
    looks::{self, Look},
    results::Given,
};
use crate::{
    edit::{spliced, Splices},
    package::{child, children, tree},
    INVALID,
};

/// The looks of cells, by their numbers, and those that are added.
pub(super) struct Styles<'a> {
    text: &'a str,
    looks: Vec<Look>,
    texts: Vec<bool>,
    new: Vec<String>,
    known: HashMap<(usize, u32), usize>,
}

impl<'a> Styles<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text: text.trim_start_matches('\u{feff}'),
            looks: looks::of_styles(text),
            texts: looks::texts(text),
            new: Vec::new(),
            known: HashMap::new(),
        }
    }

    pub fn is_text(&self, style: usize) -> bool {
        self.texts.get(style).copied().unwrap_or(false)
    }

    /// The style, or one like it that shows a date as a date and a number as a number.
    pub fn fitting(&mut self, style: usize, entry: &Entry) -> usize {
        let Entry::Value(Given::Number(number), look) = entry else {
            return style;
        };
        let has = self.looks.get(style).copied().unwrap_or_default();
        let is_moment = |look: Look| !matches!(look, Look::Plain | Look::Percent);
        let format = match look {
            Look::Plain if is_moment(has) => 0,
            Look::Date if !matches!(has, Look::Date | Look::DateTime) => 14,
            Look::DateTime if has != Look::DateTime => 22,
            Look::Time if !matches!(has, Look::Time | Look::Elapsed) => 20,
            Look::Percent if has != Look::Percent => {
                let is_whole = (number * 100.0).round() == number * 100.0;
                if is_whole {
                    9
                } else {
                    10
                }
            }
            _ => return style,
        };
        if let Some(known) = self.known.get(&(style, format)) {
            return *known;
        }
        let Some(new) = self.like(style, format) else {
            return style;
        };
        let at = self.looks.len();
        self.looks.push(*look);
        self.texts.push(false);
        self.new.push(new);
        self.known.insert((style, format), at);
        at
    }

    /// A style as the file writes it, with another format of numbers.
    fn like(&self, style: usize, format: u32) -> Option<String> {
        let tree = tree(self.text)?;
        let cells = child(tree.root_element(), "cellXfs")?;
        let old = children(cells, "xf").nth(style)?;
        let mut splices: Splices = Vec::new();
        for name in ["numFmtId", "applyNumberFormat"] {
            if let Some(attribute) = old.attribute_node(name) {
                splices.push((attribute.range(), String::new()));
            }
        }
        let start = old.range().start;
        let tag = self.text[start..].find([' ', '/', '>', '\n', '\r', '\t'])? + start;
        let new = format!(" numFmtId=\"{format}\" applyNumberFormat=\"1\"");
        splices.push((tag..tag, new));
        let inside = splices
            .into_iter()
            .map(|(at, new)| (at.start - start..at.end - start, new));
        spliced(&self.text[old.range()], inside.collect()).ok()
    }

    /// The part with the styles that were added, or `None` when none were.
    pub fn finish(self) -> Result<Option<String>, String> {
        if self.new.is_empty() {
            return Ok(None);
        }
        let tree = tree(self.text).ok_or(INVALID)?;
        let cells = child(tree.root_element(), "cellXfs").ok_or(INVALID)?;
        let end = cells.last_child().ok_or(INVALID)?.range().end;
        let mut splices = vec![(end..end, self.new.concat())];
        if let Some(count) = cells.attribute_node("count") {
            splices.push((count.range_value(), self.looks.len().to_string()));
        }
        spliced(self.text, splices).map(Some)
    }
}
