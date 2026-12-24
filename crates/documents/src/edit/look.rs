//! What is new in a file, made to look like what is there.

use roxmltree::{Document, Node};

use super::{map::Row, out::own_texts, text_in, At, File};
use crate::{
    package::{child, children, value},
    word,
};

/// Notes of who changed a look and when, and what belongs to one place only.
const NOT_COPIED: &[&str] = &[
    "sectPr",
    "pPrChange",
    "rPrChange",
    "tcPrChange",
    "trPrChange",
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "cellIns",
    "cellDel",
    "vanish",
    "hlinkClick",
    "hlinkMouseOver",
    "tblHeader",
    "cnfStyle",
    "extLst",
];

/// How a paragraph and the text in it look, as the file writes it.
#[derive(Debug, Clone, Default)]
pub(super) struct Look {
    pub paragraph: String,
    pub run: String,
}

impl Look {
    pub fn of(file: &File, paragraph: At) -> Self {
        let node = file.node(paragraph);
        let part = paragraph.0;
        let copy = |node: Node| copied(file, (part, node.id()), &[]);
        let look = child(node, "pPr");
        let is_link = |text: &Node| {
            text.ancestors()
                .any(|around| around.tag_name().name() == "hyperlink")
        };
        let longest = own_texts(node)
            .filter(|text| !is_link(text))
            .max_by_key(|text| text_in(*text).trim().len());
        let run = match longest.and_then(|text| text.parent()) {
            Some(run) => child(run, "rPr").map(copy),
            // An empty paragraph says how a text in it would look.
            None => look
                .and_then(|look| child(look, "rPr"))
                .or_else(|| child(node, "endParaRPr"))
                .map(copy)
                .map(|look| look.replace("endParaRPr", "rPr")),
        };
        Self {
            paragraph: look.map(copy).unwrap_or_default(),
            run: run.unwrap_or_default(),
        }
    }

    /// The look of headings of this level where the file has none yet.
    pub fn heading(styles: Option<&Document>, w: &str, level: usize) -> Self {
        let of_level = styles.and_then(|styles| {
            let headings = word::headings(styles);
            let named = |style: &Node| {
                let name = child(*style, "name").and_then(|name| value(name, "val"));
                name.is_some_and(|name| name.to_lowercase().starts_with("heading"))
            };
            let mut all: Vec<_> = children(styles.root_element(), "style")
                .filter(|style| value(*style, "type") == Some("paragraph"))
                .filter(|style| {
                    let id = value(*style, "styleId");
                    id.and_then(|id| headings.get(id)) == Some(&(level - 1))
                })
                .collect();
            all.sort_by_key(|style| !named(style));
            value(*all.first()?, "styleId")
        });
        match of_level {
            Some(style) => Self {
                paragraph: format!("<{w}pPr><{w}pStyle {w}val=\"{style}\"/></{w}pPr>"),
                run: String::new(),
            },
            None => Self {
                paragraph: format!(
                    "<{w}pPr><{w}keepNext/><{w}spacing {w}before=\"240\" {w}after=\"80\"/>\
                     <{w}outlineLvl {w}val=\"{}\"/></{w}pPr>",
                    level - 1
                ),
                run: format!(
                    "<{w}rPr><{w}b/><{w}sz {w}val=\"{}\"/></{w}rPr>",
                    36_usize.saturating_sub(level * 4).max(24)
                ),
            },
        }
    }

    /// The same look this far down in a list or on a slide.
    pub fn at_level(mut self, file: &File, p: &str, level: usize) -> Self {
        let own = &self.paragraph;
        if file.is_word() {
            if let Some((before, after)) = own.split_once("ilvl ") {
                if let Some((name, rest)) = after.split_once('"') {
                    if let Some((_, rest)) = rest.split_once('"') {
                        self.paragraph = format!("{before}ilvl {name}\"{level}\"{rest}");
                    }
                }
            }
            return self;
        }
        let own = if own.is_empty() {
            format!("<{p}pPr/>")
        } else {
            own.clone()
        };
        let tag = own.find('>').unwrap_or(own.len());
        let (head, rest) = own.split_at(tag);
        let head = match head.split_once(" lvl=\"") {
            Some((before, after)) => {
                let after = after.split_once('"').map_or("", |(_, after)| after);
                format!("{before}{after}")
            }
            None => head.to_owned(),
        };
        let name = format!("<{p}pPr");
        let after = head.strip_prefix(&name).unwrap_or_default();
        let level = if level > 0 {
            format!(" lvl=\"{level}\"")
        } else {
            String::new()
        };
        self.paragraph = format!("{name}{level}{after}{rest}");
        self
    }

    /// A paragraph with this look.
    pub fn paragraph(&self, file: &File, p: &str, text: &str) -> String {
        let run = if text.is_empty() {
            String::new()
        } else {
            file.run(p, &self.run, text)
        };
        format!("<{p}p>{}{run}</{p}p>", self.paragraph)
    }
}

/// An element as it is written, without what is not copied.
fn copied(file: &File, at: At, more: &[&str]) -> String {
    let node = file.node(at);
    let start = node.range().start;
    let mut out = String::new();
    let mut reached = start;
    let whole = &file.parts[at.0].text;
    for part in node.descendants().skip(1).filter(Node::is_element) {
        let name = part.tag_name().name();
        let range = part.range();
        if range.start >= reached && (NOT_COPIED.contains(&name) || more.contains(&name)) {
            out.push_str(&whole[reached..range.start]);
            reached = range.end;
        }
    }
    out.push_str(&whole[reached..node.range().end]);
    out
}

/// What a line of the table's text holds, cell by cell.
pub(super) type Cells = Vec<String>;

/// Whether the cell is the rest of one in a row above it.
fn goes_on(cell: Node) -> bool {
    let merge = child(cell, "tcPr").and_then(|look| child(look, "vMerge"));
    let in_word = merge.is_some_and(|merge| value(merge, "val").is_none_or(|v| v == "continue"));
    in_word || cell.attribute("vMerge") == Some("1")
}

/// Whether other rows need this one, or it needs them.
pub(super) fn is_merged(file: &File, row: &Row) -> bool {
    let mut cells = row.columns.iter().flatten();
    cells.any(|cell| {
        let cell = file.node(*cell);
        goes_on(cell) || cell.has_attribute("rowSpan")
    })
}

/// A row that looks like `source` and goes before `next`.
pub(super) fn row(
    file: &File,
    source: &Row,
    next: Option<&Row>,
    cells: &Cells,
) -> Result<String, String> {
    let part = source.row.0;
    let w = file.prefix(source.row);
    let node = file.node(source.row);
    let mut out = match node.attribute("h") {
        Some(high) if !file.is_word() => format!("<{w}tr h=\"{high}\">"),
        _ => format!("<{w}tr>"),
    };
    if let Some(look) = child(node, "trPr") {
        out.push_str(&copied(file, (part, look.id()), &[]));
    }
    for (column, text) in cells.iter().enumerate() {
        let Some(cell) = source.columns.get(column).copied().flatten() else {
            if text.is_empty() {
                continue;
            }
            return Err(format!(
                "Cell {} of the new row is part of the one before it",
                column + 1
            ));
        };
        let below = next.and_then(|next| next.columns.get(column).copied().flatten());
        let below = below.filter(|below| goes_on(file.node(*below)));
        if below.is_some() && (!text.is_empty() || !file.is_word()) {
            return Err(format!(
                "Column {} is one cell over several rows here, so a row cannot go between them",
                column + 1
            ));
        }
        let look = child(file.node(below.unwrap_or(cell)), "tcPr");
        let without: &[&str] = if below.is_some() { &[] } else { &["vMerge"] };
        let look = look.map(|look| copied(file, (part, look.id()), without));
        let look = look.unwrap_or_default();
        let first = file
            .node(cell)
            .descendants()
            .find(|p| p.tag_name().name() == "p");
        let first = first
            .map(|first| Look::of(file, (part, first.id())))
            .unwrap_or_default();
        let says = first.paragraph(file, w, text);
        out.push_str(&if file.is_word() {
            format!("<{w}tc>{look}{says}</{w}tc>")
        } else {
            let wide = ["gridSpan", "hMerge"].iter().filter_map(|name| {
                let value = file.node(cell).attribute(*name)?;
                Some(format!(" {name}=\"{value}\""))
            });
            format!(
                "<{w}tc{}><{w}txBody><{w}bodyPr/><{w}lstStyle/>{says}</{w}txBody>{look}</{w}tc>",
                wide.collect::<String>()
            )
        });
    }
    out.push_str(&format!("</{w}tr>"));
    Ok(out)
}

/// A table of its own in a letter, which looks like the one `like` is of.
pub(super) fn table(file: &File, w: &str, like: Option<[&Row; 2]>, rows: &[Cells]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let old = like.map(|[head, _]| file.node(head.table));
    let widths = old.and_then(|old| child(old, "tblGrid")).map(|grid| {
        let widths = children(grid, "gridCol").filter_map(|column| value(column, "w"));
        widths.filter_map(|width| width.parse::<usize>().ok()).sum()
    });
    let width = widths.filter(|width| *width > 0).unwrap_or(9000) / columns;
    let look = old.and_then(|old| child(old, "tblPr")).map(|look| {
        let part = like.expect("has a table").as_ref()[0].table.0;
        copied(file, (part, look.id()), &[])
    });
    let look = look.unwrap_or_else(|| {
        let line = |side: &str| {
            format!("<{w}{side} {w}val=\"single\" {w}sz=\"4\" {w}space=\"0\" {w}color=\"auto\"/>")
        };
        let lines = ["top", "left", "bottom", "right", "insideH", "insideV"]
            .map(line)
            .concat();
        format!(
            "<{w}tblPr><{w}tblW {w}w=\"0\" {w}type=\"auto\"/>\
             <{w}tblBorders>{lines}</{w}tblBorders></{w}tblPr>"
        )
    });
    let grid = format!("<{w}gridCol {w}w=\"{width}\"/>").repeat(columns);
    let mut out = format!("<{w}tbl>{look}<{w}tblGrid>{grid}</{w}tblGrid>");
    for (at, cells) in rows.iter().enumerate() {
        out.push_str(&format!("<{w}tr>"));
        for column in 0..columns {
            let like = like.and_then(|like| {
                let row = like[at.min(1)];
                let own = row.columns.get(column).copied().flatten();
                own.or_else(|| row.columns.iter().flatten().next().copied())
            });
            let (look, first) = like.map_or_else(
                || {
                    let bold = format!("<{w}rPr><{w}b/></{w}rPr>");
                    let run = if at == 0 { bold } else { String::new() };
                    let paragraph = String::new();
                    (String::new(), Look { paragraph, run })
                },
                |cell| {
                    let node = file.node(cell);
                    let own = ["tcW", "gridSpan", "vMerge", "hMerge"];
                    let look = child(node, "tcPr")
                        .into_iter()
                        .flat_map(|look| look.children());
                    let look = look.filter(Node::is_element).filter(|part| {
                        let name = part.tag_name().name();
                        !own.contains(&name) && !NOT_COPIED.contains(&name)
                    });
                    let look = look.map(|part| file.raw((cell.0, part.id())));
                    let first = node.descendants().find(|p| p.tag_name().name() == "p");
                    let first = first.map(|first| Look::of(file, (cell.0, first.id())));
                    (look.collect(), first.unwrap_or_default())
                },
            );
            let text = cells.get(column).map_or("", String::as_str);
            out.push_str(&format!(
                "<{w}tc><{w}tcPr><{w}tcW {w}w=\"{width}\" {w}type=\"dxa\"/>{look}</{w}tcPr>{}</{w}tc>",
                first.paragraph(file, w, text)
            ));
        }
        out.push_str(&format!("</{w}tr>"));
    }
    out.push_str(&format!("</{w}tbl>"));
    out
}
