//! The texts that make up a line or a cell, and changes in them.

use std::ops::Range;

use roxmltree::Node;
use similar::{Algorithm, DiffOp, DiffTag, capture_diff_slices};

use super::{At, File, Said, Span, out::Out, short, text_in};
use crate::{
    package::{child, is_on, value},
    word::bullet,
};

/// A line or a cell, piece by piece.
pub(super) struct Strand {
    at: Range<usize>,
    segments: Vec<Segment>,
    /// In a cell a line ends with `<br>`, and `|` is written `\|`.
    is_cell: bool,
    /// What goes before the first and after the last piece, where no text is to put it in.
    front: String,
    back: String,
}

struct Segment {
    at: Range<usize>,
    kind: Kind,
    /// Places in it and what goes there.
    edits: Vec<(Range<usize>, String)>,
    is_gone: bool,
}

enum Kind {
    Text {
        node: At,
        before: String,
        after: String,
    },
    /// A tab, the end of a line and the like: an element of its own.
    Soft(At),
    /// Where the next paragraph begins.
    Break,
    /// What the text only names, such as a note, a link's address or a picture.
    Fixed,
}

impl Kind {
    fn blank(node: At) -> Self {
        let (before, after) = (String::new(), String::new());
        Self::Text {
            node,
            before,
            after,
        }
    }
}

impl Strand {
    /// The pieces of the text in `at`.
    pub(crate) fn new(file: &File, said: &Said, at: Range<usize>, is_cell: bool) -> Self {
        let mut strand = Self {
            at: at.clone(),
            segments: Vec::new(),
            is_cell,
            front: String::new(),
            back: String::new(),
        };
        let mut reached = at.start;
        let mut last = None;
        let is_text = |span: &&Span| super::is_text(&file.node(span.node));
        for span in said.spans_in(&at).iter().filter(is_text) {
            let start = span.at.start.max(reached);
            strand.gap(file, said, reached..start, last, Some(span.node));
            let node = file.node(span.node);
            let here = start..span.at.end.min(at.end);
            let own = [
                &span.before,
                &*strand.plain(&said.text[here.clone()]),
                &span.after,
            ];
            let is_whole = here == span.at && own.concat() == text_in(node).replace('\t', " ");
            let is_math = node.ancestors().any(|a| a.tag_name().name() == "oMath");
            let kind = if (is_whole || own.concat() == text_in(node)) && !is_math {
                Kind::Text {
                    node: span.node,
                    before: span.before.clone(),
                    after: span.after.clone(),
                }
            } else {
                Kind::Fixed
            };
            reached = here.end;
            strand.push(here, kind);
            last = Some(span.node);
        }
        strand.gap(file, said, reached..at.end, last, None);
        strand
    }

    fn push(&mut self, at: Range<usize>, kind: Kind) {
        self.segments.push(Segment {
            at,
            kind,
            edits: Vec::new(),
            is_gone: false,
        });
    }

    /// What a text of this strand is in the file.
    fn plain(&self, text: &str) -> String {
        if self.is_cell {
            text.replace("\\|", "|").replace("<br>", "\n")
        } else {
            text.to_owned()
        }
    }

    fn gap(&mut self, file: &File, said: &Said, at: Range<usize>, a: Option<At>, b: Option<At>) {
        let text = &said.text[at.clone()];
        if text.is_empty() {
            return;
        }
        let paragraph = |node: Option<At>| file.around(node?, "p");
        let (before, after) = (paragraph(a), paragraph(b));
        if before.is_some() && after.is_some() && before != after {
            let ends = [if self.is_cell { "<br>" } else { "\n" }, " / "];
            let is_break = ends.iter().any(|end| text.replace(end, "").is_empty());
            self.push(at, if is_break { Kind::Break } else { Kind::Fixed });
            return;
        }
        let Some(paragraph) = before.or(after) else {
            self.push(at, Kind::Fixed);
            return;
        };
        let (softs, rest) = Self::softs(file, paragraph, a, b, text, self.is_cell);
        let of_gap = |part: &Range<usize>| at.start + part.start..at.start + part.end;
        let mut all: Vec<_> = softs
            .into_iter()
            .map(|(node, part)| match file.node(node).tag_name().name() {
                "t" => (of_gap(&part), Kind::blank(node)),
                _ => (of_gap(&part), Kind::Soft(node)),
            })
            .collect();
        if !rest.is_empty() {
            all.push((of_gap(&rest), Kind::Fixed));
        }
        all.sort_by_key(|(part, _)| part.start);
        for (part, kind) in all {
            self.push(part, kind);
        }
    }

    /// The elements between two texts of a paragraph that `gap` begins and ends with, each with
    /// where in it, and what is left between them.
    pub(crate) fn softs(
        file: &File,
        paragraph: At,
        from: Option<At>,
        to: Option<At>,
        gap: &str,
        is_cell: bool,
    ) -> (Vec<(At, Range<usize>)>, Range<usize>) {
        let is_between = |node: &Node| {
            let id = node.id().get();
            from.is_none_or(|from| id > from.1.get()) && to.is_none_or(|to| id < to.1.get())
        };
        let all = file.node(paragraph).descendants().filter(is_between);
        let all = all.filter_map(|node| {
            let said = soft(node, paragraph)?;
            let said = if is_cell {
                said.replace('\n', "<br>").replace('\t', " ")
            } else {
                said
            };
            Some(((paragraph.0, node.id()), said))
        });
        let mut all = all.collect::<std::collections::VecDeque<_>>();
        let mut found = Vec::new();
        let (mut start, mut end) = (0, gap.len());
        while let Some((node, said)) = all.front() {
            let rest = &gap[start..end];
            // White space is left out at the end of a line.
            let is_cut = !rest.is_empty() && to.is_none() && said.starts_with(rest);
            let long = if is_cut { rest.len() } else { said.len() };
            if rest.is_empty() || !(is_cut || rest.starts_with(said.as_str())) {
                break;
            }
            found.push((*node, start..start + long));
            start += long;
            all.pop_front();
        }
        while let Some((node, said)) = all.pop_back() {
            if start == end || !gap[start..end].ends_with(&said) {
                break;
            }
            found.push((node, end - said.len()..end));
            end -= said.len();
        }
        (found, start..end)
    }

    /// Makes the strand say `new`.
    pub(crate) fn change(&mut self, said: &str, new: &str) -> Result<(), String> {
        // What only stands for something is still there, and tells the places between apart.
        let is_fixed = |segment: &&Segment| matches!(segment.kind, Kind::Fixed);
        let fixed = self.segments.iter().filter(is_fixed);
        let fixed: Vec<_> = fixed.map(|segment| segment.at.clone()).collect();
        let (mut start, mut rest) = (self.at.start, new);
        for at in fixed {
            let Some((before, after)) = rest.split_once(&said[at.clone()]) else {
                return Err(not_text(&said[at]));
            };
            self.change_between(said, start..at.start, before)?;
            (start, rest) = (at.end, after);
        }
        self.change_between(said, start..self.at.end, rest)
    }

    fn change_between(&mut self, said: &str, at: Range<usize>, new: &str) -> Result<(), String> {
        let old = &said[at.clone()];
        let (a, b) = (words(old), words(new));
        let mut ops = capture_diff_slices(Algorithm::Myers, &a, &b);
        if shared(&ops, &a) * 3 < old.len() {
            // Too little is left of it to keep the look of each word: all between what is the
            // same at both ends changes.
            let same = |pairs: &mut dyn Iterator<Item = (&&str, &&str)>| {
                pairs.take_while(|(a, b)| a == b).count()
            };
            let front = same(&mut a.iter().zip(&b));
            let back = same(&mut a[front..].iter().rev().zip(b[front..].iter().rev()));
            ops = vec![DiffOp::Replace {
                old_index: front,
                old_len: a.len() - front - back,
                new_index: front,
                new_len: b.len() - front - back,
            }];
        }
        let place =
            |words: &[&str], end: usize| words[..end].iter().map(|w| w.len()).sum::<usize>();
        for op in ops {
            let (tag, from, to) = op.as_tag_tuple();
            if tag != DiffTag::Equal {
                let from = at.start + place(&a, from.start)..at.start + place(&a, from.end);
                self.replace(said, from, &new[place(&b, to.start)..place(&b, to.end)])?;
            }
        }
        Ok(())
    }

    fn replace(&mut self, said: &str, at: Range<usize>, new: &str) -> Result<(), String> {
        // It gets the look of the text it stands for the most of.
        let mut home: Option<(usize, usize)> = None;
        for (index, segment) in self.segments.iter_mut().enumerate() {
            let here = segment.at.start.max(at.start)..segment.at.end.min(at.end);
            if here.is_empty() {
                continue;
            }
            match segment.kind {
                Kind::Text { .. } => {
                    if home.is_none_or(|(_, most)| most < here.len()) {
                        home = Some((index, here.len()));
                    }
                    segment.edits.push((here, String::new()));
                }
                Kind::Soft(_) | Kind::Break if here == segment.at => segment.is_gone = true,
                _ => return Err(not_text(&said[segment.at.clone()])),
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        if let Some((index, _)) = home {
            if let Some(edit) = self.segments[index].edits.last_mut() {
                edit.1 = new.to_owned();
            }
            return Ok(());
        }
        let text_at = |place: usize, holds: fn(&Range<usize>, usize) -> bool| {
            let is_text = |segment: &Segment| matches!(segment.kind, Kind::Text { .. });
            let mut all = self.segments.iter();
            let found = all.position(|segment| is_text(segment) && holds(&segment.at, place));
            Some((found?, place))
        };
        // In the text the place is in or at the end of, or else in the one that begins there.
        let home = text_at(at.start, |text, place| {
            text.start < place && place <= text.end
        })
        .or_else(|| text_at(at.end, |text, place| text.start == place));
        if let Some((index, place)) = home {
            self.segments[index]
                .edits
                .push((place..place, new.to_owned()));
        } else if at.end == self.at.end && !self.segments.is_empty() {
            self.back.push_str(new);
        } else if at.start == self.at.start {
            self.front.push_str(new);
        } else {
            return Err(format!(
                "There is no text to add to before: {}",
                short(&said[at.end..])
            ));
        }
        Ok(())
    }

    /// What is left of a segment.
    fn now(&self, segment: &Segment, said: &str) -> String {
        if segment.is_gone {
            return String::new();
        }
        let mut now = String::new();
        let mut reached = segment.at.start;
        for (at, new) in &segment.edits {
            now.push_str(&said[reached..at.start]);
            now.push_str(new);
            reached = at.end;
        }
        now + &said[reached..segment.at.end]
    }

    /// Writes the changes. `paragraph` is where the text goes if the strand has none.
    pub(crate) fn write(
        &self,
        file: &File,
        said: &str,
        paragraph: At,
        out: &mut Out,
    ) -> Result<(), String> {
        // The paragraphs, each with its segments and whether it goes on with the one before.
        let mut all: Vec<(Vec<&Segment>, bool)> = vec![(Vec::new(), false)];
        for segment in &self.segments {
            match segment.kind {
                Kind::Break => all.push((Vec::new(), segment.is_gone)),
                _ => all.last_mut().expect("begins with one").0.push(segment),
            }
        }
        let place = |segments: &[&Segment]| {
            let mut nodes = segments.iter().filter_map(|segment| segment.node());
            nodes.find_map(|node| file.around(node, "p"))
        };
        let says = |segments: &[&Segment]| -> String {
            segments
                .iter()
                .map(|segment| self.now(segment, said))
                .collect()
        };
        let mut added: Vec<(At, String)> = Vec::new();
        while let Some((segments, goes_on)) = all.pop() {
            let last = all.last_mut();
            if let Some((before, _)) = last.filter(|_| goes_on) {
                let (own, other) = (says(&segments), says(before));
                if let Some(empty) = place(if own.is_empty() { &segments } else { before })
                    && (own.is_empty() || other.is_empty())
                {
                    out.remove_paragraph(empty)?;
                    if !own.is_empty() {
                        *before = segments;
                    }
                    continue;
                }
                let has_fixed = segments.iter().any(|segment| segment.node().is_none());
                let home = before.iter().rev().find_map(|segment| match segment.kind {
                    Kind::Text { node, .. } => Some(node),
                    _ => None,
                });
                let (Some(home), Some(paragraph), false) = (home, place(&segments), has_fixed)
                else {
                    return Err(format!(
                        "Two paragraphs here cannot be made one: {}",
                        short(&own)
                    ));
                };
                added.push((home, own));
                out.remove_paragraph(paragraph)?;
                continue;
            }
            for segment in segments {
                match &segment.kind {
                    Kind::Soft(node) if segment.is_gone => out.remove(*node),
                    Kind::Text {
                        node,
                        before,
                        after,
                    } => {
                        let more: Vec<_> = added.extract_if(.., |(home, _)| home == node).collect();
                        if segment.edits.is_empty() && more.is_empty() {
                            continue;
                        }
                        let more: String = more.into_iter().rev().map(|(_, text)| text).collect();
                        let now = self.plain(&(self.now(segment, said) + &more));
                        out.set_text(*node, &format!("{before}{now}{after}"))?;
                    }
                    _ => {}
                }
            }
        }
        for (text, is_end) in [(&self.front, false), (&self.back, true)] {
            if !text.is_empty() {
                let mut nodes = self.segments.iter().filter_map(Segment::node);
                let node = if is_end {
                    nodes.next_back()
                } else {
                    nodes.next()
                };
                let home = node.and_then(|node| file.around(node, "p"));
                out.add_text(home.unwrap_or(paragraph), &self.plain(text), is_end);
            }
        }
        Ok(())
    }
}

impl Segment {
    fn node(&self) -> Option<At> {
        match self.kind {
            Kind::Text { node, .. } | Kind::Soft(node) => Some(node),
            Kind::Break | Kind::Fixed => None,
        }
    }
}

fn not_text(line: &str) -> String {
    format!(
        "The text can be changed here, but not what stands for a picture, a note, a link or an \
         equation: {}",
        short(line)
    )
}

/// What an element that is no text of its own says in its paragraph.
fn soft(node: Node, paragraph: At) -> Option<String> {
    let said = match node.tag_name().name() {
        "t" => {
            let text = text_in(node);
            (!text.is_empty() && text.trim().is_empty()).then_some(text)?
        }
        "tab" | "ptab" => "\t".to_owned(),
        "br" | "cr" => "\n".to_owned(),
        "noBreakHyphen" => "-".to_owned(),
        "sym" => {
            let code = u32::from_str_radix(value(node, "char")?, 16).ok()?;
            bullet(char::from_u32(code)?).to_string()
        }
        _ => return None,
    };
    let mut within = node.ancestors().skip(1);
    let own = within.find(|a| matches!(a.tag_name().name(), "p" | "del" | "moveFrom" | "pPr"))?;
    let run = node.parent()?;
    let is_hidden = child(run, "rPr")
        .and_then(|look| child(look, "vanish"))
        .is_some_and(|vanish| is_on(value(vanish, "val")));
    (own.id() == paragraph.1 && !is_hidden).then_some(said)
}

/// The words of a text and all between them, letter by letter.
fn words(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        // An accent may be a letter of its own.
        let in_word = |c: char| c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&c);
        let long = if in_word(first) {
            rest.find(|c| !in_word(c)).unwrap_or(rest.len())
        } else {
            let whole = ["<br>", "\\|"].into_iter();
            let mut whole = whole.filter(|whole| rest.starts_with(whole));
            whole.next().map_or(first.len_utf8(), str::len)
        };
        found.push(&rest[..long]);
        rest = &rest[long..];
    }
    found
}

/// How much of the text `old` is made of stays.
fn shared(ops: &[DiffOp], old: &[&str]) -> usize {
    let same = ops.iter().filter(|op| op.tag() == DiffTag::Equal);
    let words = same.flat_map(|op| &old[op.old_range()]);
    words
        .filter(|word| !word.trim().is_empty())
        .map(|word| word.len())
        .sum()
}

/// How alike two lines are, from 0 to 1.
pub(super) fn likeness(a: &str, b: &str) -> f32 {
    let (old, new) = (words(a), words(b));
    let ops = capture_diff_slices(Algorithm::Myers, &old, &new);
    2.0 * shared(&ops, &old) as f32 / (a.len() + b.len()).max(1) as f32
}
