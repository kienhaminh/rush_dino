//! What is written into the parts.

use std::{collections::HashSet, ops::Range};

use roxmltree::Node;

use super::{At, File, Splices, escaped, look::Look, short, text_in};
use crate::package::{child, value};

pub(super) struct Out<'a> {
    pub file: &'a File<'a>,
    splices: Vec<Splices>,
    /// Elements that go, with all in them.
    gone: HashSet<At>,
}

impl<'a> Out<'a> {
    pub(crate) fn new(file: &'a File<'a>) -> Self {
        Self {
            file,
            splices: file.parts.iter().map(|_| Vec::new()).collect(),
            gone: HashSet::new(),
        }
    }

    pub(crate) fn finish(self) -> Vec<Splices> {
        let mut all = self.splices;
        for (part, splices) in all.iter_mut().enumerate() {
            let gone = self.gone.iter().filter(|at| at.0 == part);
            let gone: Vec<_> = gone.map(|at| self.file.node(*at).range()).collect();
            // What is changed inside something that goes goes with it.
            splices.retain(|(at, _)| {
                !gone.iter().any(|gone| {
                    gone != at
                        && gone.start <= at.start
                        && at.end <= gone.end
                        && !(at.is_empty() && (at.start == gone.start || at.end == gone.end))
                })
            });
        }
        all
    }

    /// Puts `new` in place of the element.
    fn put(&mut self, at: At, range: Range<usize>, new: String) {
        self.splices[at.0].push((range, new));
    }

    pub(crate) fn is_gone(&self, at: At) -> bool {
        self.gone.contains(&at)
    }

    pub(crate) fn remove(&mut self, at: At) {
        self.leave(at, |_, _| String::new());
    }

    /// Removes the element and those that stand for it but for what `rest` says of them.
    fn leave(&mut self, at: At, rest: impl Fn(&File, At) -> String) {
        for at in self.file.each(at) {
            if self.gone.insert(at) {
                self.put(at, self.file.node(at).range(), rest(self.file, at));
            }
        }
    }

    /// Removes a paragraph, or its text where one has to stay.
    pub(crate) fn remove_paragraph(&mut self, at: At) -> Result<(), String> {
        let node = self.file.node(at);
        let fields = |kind: &str| {
            let is_kind = |part: &Node| {
                part.tag_name().name() == "fldChar" && value(*part, "fldCharType") == Some(kind)
            };
            node.descendants().filter(is_kind).count()
        };
        if fields("begin") != fields("end") {
            return Err(format!(
                "Word builds this part itself, as it does a table of contents: {}",
                short(&own_texts(node).map(text_in).collect::<String>())
            ));
        }
        if self.must_stay(at, node) {
            for text in own_texts(node) {
                self.set_text((at.0, text.id()), "")?;
            }
            return Ok(());
        }
        self.leave(at, ends_of_ranges);
        Ok(())
    }

    /// Whether the paragraph holds what follows or the place it is in: a section's layout, or
    /// the only or last paragraph of a cell, a box or a note.
    fn must_stay(&self, at: At, node: Node) -> bool {
        let holds = |name: &str| child(node, "pPr").is_some_and(|look| child(look, name).is_some());
        if holds("sectPr") {
            return true;
        }
        let is_block = |other: &Node| {
            matches!(other.tag_name().name(), "p" | "tbl" | "sdt" | "customXml")
                && !self.gone.contains(&(at.0, other.id()))
        };
        let next = node.next_siblings().skip(1).find(is_block);
        let last = node.prev_siblings().skip(1).find(is_block);
        let is_body = node
            .parent()
            .is_some_and(|parent| parent.tag_name().name() == "body");
        let ends_well = last.map_or(is_body, |last| last.tag_name().name() == "p");
        next.is_none() && !ends_well
    }

    /// Gives an element that holds a text another one.
    pub(crate) fn set_text(&mut self, at: At, text: &str) -> Result<(), String> {
        for at in self.file.each(at) {
            let node = self.file.node(at);
            let run = node.parent();
            let in_run = run.is_some_and(|run| run.tag_name().name() == "r");
            if !in_run && text.contains('\n') {
                return Err(format!("This text is on one line: {}", short(text)));
            }
            let look = run.and_then(|run| child(run, "rPr"));
            let look = look.map_or("", |look| self.file.raw((at.0, look.id())));
            let new = self.file.texts(self.file.prefix(at), look, text);
            self.put(at, node.range(), new);
        }
        Ok(())
    }

    /// Adds a run with this text at the start or the end of a paragraph.
    pub(crate) fn add_text(&mut self, at: At, text: &str, is_end: bool) {
        for at in self.file.each(at) {
            let look = Look::of(self.file, at);
            let run = self.file.run(self.file.prefix(at), &look.run, text);
            let node = self.file.node(at);
            let last = node.last_child().filter(|_| is_end);
            let end = child(node, "endParaRPr").map(|end| end.range().start);
            let (range, new) = match last {
                Some(last) => {
                    let place = end.unwrap_or(last.range().end);
                    (place..place, run)
                }
                None => self.file.beginning(at, &run),
            };
            self.put(at, range, new);
        }
    }

    /// Gives a paragraph the look of another kind of line.
    pub(crate) fn set_look(&mut self, at: At, look: &Look) {
        for at in self.file.each(at) {
            let node = self.file.node(at);
            match child(node, "pPr") {
                Some(old) => self.put(at, old.range(), look.paragraph.clone()),
                None => {
                    let start = node.first_child().map(|first| first.range().start);
                    if let Some(start) = start {
                        self.put(at, start..start, look.paragraph.clone());
                    }
                }
            }
        }
    }

    /// Adds `new` before or after an element.
    pub(crate) fn insert(&mut self, at: At, is_after: bool, new: &str) {
        for at in self.file.each(at) {
            let range = self.file.node(at).range();
            let place = if is_after { range.end } else { range.start };
            self.put(at, place..place, new.to_owned());
        }
    }

    /// Adds `new` as the last in an element, before what `ends` names.
    pub(crate) fn append(&mut self, at: At, ends: &str, new: &str) {
        let node = self.file.node(at);
        let end = child(node, ends).map(|end| end.range().start);
        let last = node.last_child().map(|last| last.range().end);
        if let Some(place) = end.or(last) {
            self.put(at, place..place, new.to_owned());
        }
    }
}

/// The texts of a paragraph that are not in a box beside it.
pub(super) fn own_texts<'a>(paragraph: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    let own = move |text: &Node| {
        let mut around = text.ancestors().skip(1);
        let nearest = around.find(|node| node.tag_name().name() == "p");
        nearest.is_some_and(|nearest| nearest.id() == paragraph.id())
    };
    paragraph.descendants().filter(super::is_text).filter(own)
}

/// Bookmarks and comments that begin or end in a paragraph but not both: the file needs both.
fn ends_of_ranges(file: &File, at: At) -> String {
    let paragraph = file.node(at);
    let ends: Vec<_> = paragraph
        .descendants()
        .filter_map(|node| {
            let name = node.tag_name().name();
            let of = name
                .strip_suffix("RangeStart")
                .or(name.strip_suffix("RangeEnd"));
            let of = of
                .or(name.strip_suffix("Start"))
                .or(name.strip_suffix("End"));
            Some((of?, value(node, "id")?, node))
        })
        .collect();
    let alone = ends.iter().filter(|(of, id, node)| {
        let pair = |other: &&(&str, &str, Node)| {
            other.0 == *of && other.1 == *id && other.2.id() != node.id()
        };
        !ends.iter().any(|other| pair(&other))
    });
    alone
        .map(|(_, _, node)| file.raw((at.0, node.id())))
        .collect()
}

impl File<'_> {
    /// Where a run at the start of a paragraph goes, and what goes there.
    pub(super) fn beginning(&self, at: At, run: &str) -> (Range<usize>, String) {
        let node = self.node(at);
        let place = match (child(node, "pPr"), node.first_child()) {
            (Some(look), _) => look.range().end,
            (None, Some(first)) => first.range().start,
            (None, None) => {
                let name = format!("{}p", self.prefix(at));
                let open = self.raw(at).split('>').next().unwrap_or_default();
                let open = open.trim_end_matches('/');
                return (node.range(), format!("{open}>{run}</{name}>"));
            }
        };
        (place..place, run.to_owned())
    }

    /// Text as the inside of a run that looks like `look`.
    pub(super) fn texts(&self, w: &str, look: &str, text: &str) -> String {
        if !self.is_word() {
            let lines = text.split('\n').map(escaped);
            let end = format!("</{w}t></{w}r><{w}br>{look}</{w}br><{w}r>{look}<{w}t>");
            return format!("<{w}t>{}</{w}t>", lines.collect::<Vec<_>>().join(&end));
        }
        let mut out = String::new();
        for piece in text.split_inclusive(['\t', '\n']) {
            let end = piece.chars().next_back();
            let said = piece.trim_end_matches(['\t', '\n']);
            if !said.is_empty() {
                let said = escaped(said);
                out.push_str(&format!("<{w}t xml:space=\"preserve\">{said}</{w}t>"));
            }
            match end {
                Some('\t') => out.push_str(&format!("<{w}tab/>")),
                Some('\n') => out.push_str(&format!("<{w}br/>")),
                _ => {}
            }
        }
        out
    }

    pub(super) fn run(&self, w: &str, look: &str, text: &str) -> String {
        format!("<{w}r>{look}{}</{w}r>", self.texts(w, look, text))
    }
}
