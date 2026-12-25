//! Changes in Word documents and presentations. A bot changes the text as it read it; here every
//! line of that text is found again in the file, and only what differs is written into it. All
//! the rest of the file, its look above all, stays as it is.

use std::{borrow::Cow, collections::HashMap, io::Cursor, ops::Range};

use roxmltree::{Document, Node, NodeId};

use crate::{
    package::{children, tree, Package},
    read_as, slides, word, DocumentKind, Written, EMPTY, INVALID,
};

mod follow;
mod lines;
mod look;
mod map;
mod out;
mod strand;

/// A file that says more than this is read, but not changed.
const MOST: usize = 32 * 1024 * 1024;

/// Around a text while the file is read, with its number, so that it is found again. No program
/// writes these letters: Unicode keeps them for use inside one.
const OPEN: char = '\u{FDD0}';
const NUMBERED: char = '\u{FDD1}';
const CLOSE: char = '\u{FDD2}';

/// Writes what `change` makes of the text of the file in `source` into the file. The text is the
/// one [`crate::read`] gives.
pub fn rewrite(
    kind: DocumentKind,
    source: &[u8],
    change: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Vec<u8>, String> {
    let mut package = Package::open(Cursor::new(source))?;
    if package.has("_xmlsignatures/") {
        return Err("This file is signed, and a change would break the signature".into());
    }
    let parts = parts(kind, &mut package)?;
    let trees: Vec<_> = parts
        .iter()
        .map(|part| tree(&part.text).ok_or(INVALID))
        .collect::<Result<_, _>>()?;
    let file = File::new(kind, &parts, &trees);
    let said = Said::read(&file, source)?;
    let after = change(&said.text)?;
    if after == said.text {
        return Err("The change leaves the file as it is".into());
    }

    let styles = match kind {
        DocumentKind::Docx => {
            let main = package.main("word/document.xml")?;
            let links = package.links(&main)?;
            let styles = links.values().find(|link| link.kind == "styles");
            package.optional(styles.map_or("", |link| &link.target))?
        }
        _ => String::new(),
    };
    let splices = follow::follow(&file, &said, &after, tree(&styles).as_ref())?;
    for (part, splices) in parts.iter().zip(splices) {
        if !splices.is_empty() {
            package.put(&part.name, spliced(&part.text, splices)?);
        }
    }
    let file = package.save()?;
    // Nobody looks at the file before its owner does, so it has to say what was asked.
    let now = match read_as(kind, Cursor::new(&file), MOST) {
        Ok(now) => now.text,
        Err(EMPTY) => String::new(),
        Err(problem) => return Err(problem.into()),
    };
    match lines::difference(&now, &after) {
        Some(line) => Err(format!(
            "This change could not be placed in the file, near: {}",
            short(&line)
        )),
        None => Ok(file),
    }
}

/// A part of the file that has text of its own.
struct Part {
    name: String,
    text: String,
    /// The slide it is, from 1.
    slide: Option<usize>,
}

fn parts(
    kind: DocumentKind,
    package: &mut Package<Cursor<&[u8]>>,
) -> Result<Vec<Part>, &'static str> {
    let mut names = Vec::new();
    match kind {
        DocumentKind::Docx => {
            let main = package.main("word/document.xml")?;
            let links = package.links(&main)?;
            names.push((main, None));
            let with_text = ["header", "footer", "footnotes", "endnotes", "comments"];
            let beside = links.into_values();
            let beside = beside.filter(|link| with_text.contains(&link.kind.as_str()));
            let mut beside: Vec<_> = beside.map(|link| (link.target, None)).collect();
            beside.sort();
            names.extend(beside);
        }
        DocumentKind::Pptx => {
            for (at, slide) in slides::in_order(package)?.into_iter().enumerate() {
                let links = package.links(&slide)?;
                names.push((slide, Some(at + 1)));
                let notes = links.into_values().filter(|link| link.kind == "notesSlide");
                names.extend(notes.map(|link| (link.target, None)));
            }
        }
        _ => return Err("Only Word and PowerPoint files are changed this way"),
    }
    names.dedup();
    let mut parts = Vec::new();
    for (name, slide) in names {
        let text = package.optional(&name)?;
        let text = text.trim_start_matches('\u{feff}').to_owned();
        if tree(&text).is_some() {
            parts.push(Part { name, text, slide });
        }
    }
    Ok(parts)
}

/// A node of one of the parts.
type At = (usize, NodeId);

/// The parts that say something, and where in them.
struct File<'a> {
    kind: DocumentKind,
    parts: &'a [Part],
    trees: &'a [Document<'a>],
    /// Every element that holds a text, and paragraphs without one where a text could go.
    pieces: Vec<At>,
    /// Two places that say the same, such as the headers of the first and of the other pages, or
    /// a text box and what an older Word shows of it. Only the first is read, and what changes in
    /// it changes in the second.
    twins: Vec<(At, At)>,
}

fn is_text(node: &Node) -> bool {
    node.tag_name().name() == "t" && node.children().any(|part| part.is_text())
}

fn text_in(node: Node) -> String {
    node.children().filter_map(|part| part.text()).collect()
}

/// The paragraph of a cell without any text, or one with only a picture.
fn blank<'a>(node: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    let holds = |names: &[&str]| {
        let mut inside = node.descendants().skip(1);
        inside.any(|part| names.contains(&part.tag_name().name()) || is_text(&part))
    };
    // The only cell of a table is a frame around a text, and says nothing when it is empty.
    let is_frame = || {
        let mut around = node.ancestors();
        let table = around.find(|around| around.tag_name().name() == "tbl");
        table.is_none_or(|table| map::rows(table).map(|row| map::columns(row).len()).eq([1]))
    };
    match node.tag_name().name() {
        "tc" if !is_frame() && !holds(&["tbl", "drawing", "pict", "object", "sym", "oMath"]) => {
            node.descendants()
                .find(|part| part.tag_name().name() == "p")
        }
        "p" if holds(&["pic", "imagedata"]) && !holds(&["p", "chart", "relIds"]) => Some(node),
        _ => None,
    }
}

impl<'a> File<'a> {
    fn new(kind: DocumentKind, parts: &'a [Part], trees: &'a [Document<'a>]) -> Self {
        let mut pieces = Vec::new();
        let mut twins = Vec::new();
        let mut margins: HashMap<Vec<String>, At> = HashMap::new();
        for (part, tree) in trees.iter().enumerate() {
            let texts = tree.descendants().filter(is_text);
            pieces.extend(texts.map(|text| (part, text.id())));
            let blanks = tree.descendants().filter_map(blank);
            pieces.extend(blanks.map(|paragraph| (part, paragraph.id())));
            let root = tree.root_element();
            let says = |node: Node| -> Vec<String> {
                node.descendants().filter(is_text).map(text_in).collect()
            };
            if matches!(root.tag_name().name(), "hdr" | "ftr") {
                let own = (part, root.id());
                let first = *margins.entry(says(root)).or_insert(own);
                if first != own {
                    twins.push((first, own));
                }
            }
            for node in tree.descendants() {
                if node.tag_name().name() != "AlternateContent" {
                    continue;
                }
                let shown = children(node, "Choice").next();
                let older = children(node, "Fallback").next();
                if let (Some(shown), Some(older)) = (shown, older) {
                    if says(shown) == says(older) {
                        twins.push(((part, shown.id()), (part, older.id())));
                    }
                }
            }
        }
        Self {
            kind,
            parts,
            trees,
            pieces,
            twins,
        }
    }

    fn is_word(&self) -> bool {
        self.kind == DocumentKind::Docx
    }

    fn node(&self, at: At) -> Node<'a, 'a> {
        let node = self.trees[at.0].get_node(at.1);
        node.expect("a node is of its own tree")
    }

    /// The node as it is written.
    fn raw(&self, at: At) -> &'a str {
        &self.parts[at.0].text[self.node(at).range()]
    }

    /// What stands before the names in this part, such as `w:`.
    fn prefix(&self, at: At) -> &'a str {
        let raw = &self.raw(at)[1..];
        let name = raw.split([' ', '\t', '\r', '\n', '/', '>']).next();
        let name = name.unwrap_or_default();
        name.find(':').map_or("", |colon| &name[..=colon])
    }

    /// The nearest node of this name that holds another, or is it.
    fn around(&self, at: At, name: &str) -> Option<At> {
        let mut around = self.node(at).ancestors();
        let found = around.find(|node| node.tag_name().name() == name)?;
        Some((at.0, found.id()))
    }

    /// The node and those that stand for it elsewhere.
    fn each(&self, at: At) -> Vec<At> {
        let mut all = vec![at];
        let mut next = 0;
        while let Some(&this) = all.get(next) {
            next += 1;
            let node = self.node(this);
            let name = node.tag_name().name();
            let alike = |root: At| {
                let all = self.node(root).descendants();
                all.filter(move |node| node.tag_name().name() == name)
            };
            for (first, second) in &self.twins {
                if first.0 != this.0 || !node.ancestors().any(|around| around.id() == first.1) {
                    continue;
                }
                let place = alike(*first).position(|other| other.id() == this.1);
                if alike(*first).count() != alike(*second).count() {
                    continue;
                }
                let twin = place.and_then(|place| alike(*second).nth(place));
                if let Some(twin) = twin.map(|twin| (second.0, twin.id())) {
                    if !all.contains(&twin) {
                        all.push(twin);
                    }
                }
            }
        }
        all
    }
}

/// Where a text is in all that the file says, with the white space around it that is its own.
#[derive(Debug, Clone)]
struct Span {
    at: Range<usize>,
    node: At,
    /// White space of the text that was left out where it is read.
    before: String,
    after: String,
}

/// What the file says, and where in it each text is.
struct Said {
    text: String,
    spans: Vec<Span>,
}

impl Said {
    /// Reads the file a second time with a mark around each text.
    fn read(file: &File, source: &[u8]) -> Result<Self, String> {
        let is_marked = |part: &Part| part.text.contains([OPEN, NUMBERED, CLOSE]);
        if file.parts.iter().any(is_marked) {
            return Err(INVALID.into());
        }
        let mut marks: Vec<Splices> = file.parts.iter().map(|_| Vec::new()).collect();
        for (number, piece) in file.pieces.iter().enumerate() {
            let node = file.node(*piece);
            if !is_text(&node) {
                let mark = format!("{OPEN}{number}{NUMBERED}{CLOSE}");
                let run = file.run(file.prefix(*piece), "", &mark);
                marks[piece.0].push(file.beginning(*piece, &run));
                continue;
            }
            let text = text_in(node);
            let core = text.trim();
            let (Some(first), Some(last)) = (node.first_child(), node.last_child()) else {
                continue;
            };
            if core.is_empty() {
                continue;
            }
            let (before, after) = around(&text);
            let marked = format!("{before}{OPEN}{number}{NUMBERED}{core}{CLOSE}{after}");
            marks[piece.0].push((first.range().start..last.range().end, escaped(&marked)));
        }
        let mut package = Package::open(Cursor::new(source))?;
        for (part, marks) in file.parts.iter().zip(marks) {
            package.put(&part.name, spliced(&part.text, marks)?);
        }
        let mut out = Written::new(MOST);
        if file.is_word() {
            word::read(&mut package, &mut out)?;
        } else {
            slides::read(&mut package, &mut out)?;
        }
        let mut said = Self::unmarked(&out.finish(), &file.pieces).ok_or(INVALID)?;
        said.widen(file);
        let plain = match read_as(file.kind, Cursor::new(source), MOST) {
            Ok(plain) => plain.text,
            Err(EMPTY) => String::new(),
            Err(problem) => return Err(problem.into()),
        };
        if plain.len() >= MOST {
            return Err("This file says too much to be changed here".into());
        }
        if plain != said.text {
            return Err("This file is built in a way that it cannot be changed here".into());
        }
        Ok(said)
    }

    fn unmarked(marked: &str, pieces: &[At]) -> Option<Self> {
        let mut said = Self {
            text: String::with_capacity(marked.len()),
            spans: Vec::new(),
        };
        let mut rest = marked;
        while let Some(open) = rest.find(OPEN) {
            said.text.push_str(&rest[..open]);
            let (number, inside) = rest[open + OPEN.len_utf8()..].split_once(NUMBERED)?;
            let (core, after) = inside.split_once(CLOSE)?;
            let start = said.text.len();
            said.text.push_str(core);
            said.spans.push(Span {
                at: start..said.text.len(),
                node: *pieces.get(number.parse::<usize>().ok()?)?,
                before: String::new(),
                after: String::new(),
            });
            rest = after;
        }
        said.text.push_str(rest);
        Some(said)
    }

    /// Gives each span the white space beside it that is its own.
    fn widen(&mut self, file: &File) {
        let mut reached = 0;
        for at in 0..self.spans.len() {
            let next = self.spans.get(at + 1);
            let next = next.map_or(self.text.len(), |span| span.at.start);
            let span = &mut self.spans[at];
            let node = file.node(span.node);
            if !is_text(&node) {
                continue;
            }
            let text = text_in(node);
            let (mut before, mut after) = around(&text);
            while let Some(letter) = before.chars().next_back() {
                if !self.text[reached..span.at.start].ends_with(letter) {
                    break;
                }
                span.at.start -= letter.len_utf8();
                before = &before[..before.len() - letter.len_utf8()];
            }
            while let Some(letter) = after.chars().next() {
                if !self.text[span.at.end..next].starts_with(letter) {
                    break;
                }
                span.at.end += letter.len_utf8();
                after = &after[letter.len_utf8()..];
            }
            (span.before, span.after) = (before.to_owned(), after.to_owned());
            reached = span.at.end;
        }
    }

    /// The spans that have a part in this range.
    fn spans_in(&self, range: &Range<usize>) -> &[Span] {
        let before = |span: &Span| span.at.end <= range.start && span.at.start < range.start;
        let from = self.spans.partition_point(before);
        let to = self.spans.partition_point(|span| span.at.start < range.end);
        &self.spans[from..to.max(from)]
    }
}

/// The white space a text begins and ends with.
fn around(text: &str) -> (&str, &str) {
    let start = text.len() - text.trim_start().len();
    (&text[..start], &text[start + text.trim().len()..])
}

/// The text without the marks around its pieces.
pub(crate) fn unmarked(text: &str) -> Cow<'_, str> {
    if !text.contains(OPEN) {
        return text.into();
    }
    let mut out = String::new();
    let mut is_number = false;
    for letter in text.chars() {
        match letter {
            OPEN | NUMBERED => is_number = letter == OPEN,
            CLOSE => {}
            _ if is_number => {}
            letter => out.push(letter),
        }
    }
    out.into()
}

/// Places of a part's text and what goes there.
pub(crate) type Splices = Vec<(Range<usize>, String)>;

/// The text with every splice in it. Those at one place go in the order they were made.
pub(crate) fn spliced(text: &str, mut splices: Splices) -> Result<String, String> {
    splices.sort_by_key(|(at, _)| (at.start, at.end));
    let mut out = String::with_capacity(text.len());
    let mut reached = 0;
    for (at, new) in splices {
        if at.start < reached {
            return Err("Two of the changes are in one place of the file: make them one".into());
        }
        out.push_str(&text[reached..at.start]);
        out.push_str(&new);
        reached = at.end;
    }
    out.push_str(&text[reached..]);
    Ok(out)
}

/// The text as XML holds it, without the letters XML has none for.
pub(crate) fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' => out.push(letter),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            letter => out.push(letter),
        }
    }
    out
}

/// The start of a line, for a sentence about it.
fn short(line: &str) -> String {
    let line = line.trim();
    let start: String = line.chars().take(60).collect();
    let more = if start.len() < line.len() { "…" } else { "" };
    format!("{start}{more}")
}

#[cfg(test)]
mod tests;
