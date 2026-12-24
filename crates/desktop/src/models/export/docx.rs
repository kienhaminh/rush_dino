//! A document as a Word file. Its Markdown becomes what Word has for the same thing: heading
//! styles, numbered lists, boxes to tick, tables, footnotes and links.
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader};
use markdown::mdast::{AlignKind, Html, List, Node, Table, Text};

use crate::models::canvas::decode_entities;

use super::package::{Package, RELATIONS, Relation, escaped};

const WORDS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006";
const STYLES: &str = include_str!("docx/styles.xml");

/// The lines of an A4 page with an inch around it, in twentieths of a point.
const WIDTH: u32 = 9026;
const HEIGHT: u32 = 13958;
/// How far each level of a list or a quote goes in.
const STEP: u32 = 360;
/// English Metric Units in a twentieth of a point, and in a pixel.
const EMU: u32 = 635;
const PIXEL: u32 = 9525;
/// A list goes nine levels deep in Word.
const LEVELS: usize = 9;

/// Writes `text`, a Markdown document without its front matter, as a Word file. `picture` reads
/// the picture a document names; one it cannot read leaves its description in the text.
pub fn document(
    title: Option<&str>,
    text: &str,
    picture: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let text = text.replace("\r\n", "\n");
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    let tree = markdown::to_mdast(&text, &options).map_err(|error| error.to_string())?;
    let mut writer = Writer::new(picture);
    writer.learn(&tree);
    let mut body = String::new();
    if let Some(title) = title {
        body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr>");
        write_text(&mut body, title, Look::default());
        body.push_str("</w:p>");
    }
    writer.blocks(children(&tree), Place::default(), &mut body);
    writer.finish(&body, &text)
}

/// How a piece of text looks.
#[derive(Clone, Copy, Default)]
struct Look {
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    marked: bool,
    lowered: bool,
    raised: bool,
    code: bool,
    math: bool,
    link: bool,
}

/// Where a block lies.
#[derive(Clone, Copy, Default)]
struct Place {
    indent: u32,
    quotes: u32,
    /// How many lists it is in.
    lists: usize,
    /// Its paragraphs stand apart, though they are in a list.
    apart: bool,
    /// The list it is in goes on after it.
    goes_on: bool,
    note: bool,
}

struct Writer<'a> {
    read: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// The addresses a document gives at one place and uses at others.
    addresses: HashMap<String, String>,
    footnotes: HashMap<String, Vec<Node>>,
    /// The footnotes used so far, in the order of their numbers, as Word holds them.
    noted: Vec<(String, String)>,
    /// The name each heading is linked by, in the order of the headings.
    headings: Vec<String>,
    heading: usize,
    /// Where each numbered list starts, and how deep it lies.
    numbered: Vec<(usize, u32)>,
    /// The next text starts with the mark of a callout, which is written already.
    quoted: bool,
    pictures: HashMap<String, Option<Picture>>,
    drawn: usize,
    files: Vec<(String, Vec<u8>)>,
    relations: Vec<Relation>,
    /// What footnotes refer to: they are a part of their own.
    note_relations: Vec<Relation>,
}

#[derive(Clone)]
struct Picture {
    file: String,
    width: u32,
    height: u32,
}

fn children(node: &Node) -> &[Node] {
    node.children().map_or(&[], Vec::as_slice)
}

impl<'a> Writer<'a> {
    fn new(read: &'a dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        Self {
            read,
            addresses: HashMap::new(),
            footnotes: HashMap::new(),
            noted: Vec::new(),
            headings: Vec::new(),
            heading: 0,
            numbered: Vec::new(),
            quoted: false,
            pictures: HashMap::new(),
            drawn: 0,
            files: Vec::new(),
            relations: Vec::new(),
            note_relations: Vec::new(),
        }
    }

    /// Collects what a document may use before it says what it is.
    fn learn(&mut self, node: &Node) {
        match node {
            Node::Definition(one) => {
                self.addresses
                    .entry(one.identifier.clone())
                    .or_insert_with(|| one.url.clone());
            }
            Node::FootnoteDefinition(one) => {
                self.footnotes
                    .entry(one.identifier.clone())
                    .or_insert_with(|| one.children.clone());
            }
            Node::Heading(_) => {
                let name = linked_name(&node.to_string());
                let same = |n: &String| *n == name || n.strip_prefix(&name).is_some_and(is_count);
                let known = self.headings.iter().filter(|n| same(n)).count();
                self.headings.push(match known {
                    0 => name,
                    known => format!("{name}-{known}"),
                });
            }
            _ => {}
        }
        for child in children(node) {
            self.learn(child);
        }
    }

    fn blocks(&mut self, nodes: &[Node], place: Place, out: &mut String) {
        for node in nodes {
            self.block(node, place, None, out);
        }
    }

    /// Writes one block. `mark` numbers or ticks its first paragraph.
    fn block(&mut self, node: &Node, place: Place, mark: Option<&Mark>, out: &mut String) {
        match node {
            Node::Paragraph(one) => self.paragraph(&one.children, place, mark, out),
            Node::Heading(one) => {
                let style = format!("Heading{}", one.depth.clamp(1, 6));
                let id = self.heading;
                self.heading += 1;
                out.push_str("<w:p>");
                paragraph_look(out, Some(&style), place, mark);
                let _ = write!(
                    out,
                    "<w:bookmarkStart w:id=\"{id}\" w:name=\"_heading_{id}\"/>"
                );
                self.inline(&one.children, Look::default(), place, out);
                let _ = write!(out, "<w:bookmarkEnd w:id=\"{id}\"/></w:p>");
            }
            Node::Blockquote(one) => {
                let place = Place {
                    indent: place.indent + STEP,
                    quotes: place.quotes + 1,
                    apart: true,
                    ..place
                };
                let label = one.children.first().and_then(callout);
                if let Some(label) = label {
                    out.push_str("<w:p>");
                    paragraph_look(out, Some("Quote"), place, None);
                    let look = Look {
                        bold: true,
                        ..Look::default()
                    };
                    write_text(out, label, look);
                    out.push_str("</w:p>");
                }
                self.quoted = label.is_some();
                self.blocks(&one.children, place, out);
            }
            Node::List(one) => self.list(one, place, out),
            Node::Code(one) => {
                out.push_str("<w:p>");
                paragraph_look(out, Some("Code"), place, mark);
                write_text(out, &one.value, Look::default());
                out.push_str("</w:p>");
            }
            Node::Math(one) => {
                out.push_str("<w:p>");
                paragraph_look(out, None, place, mark);
                let look = Look {
                    math: true,
                    ..Look::default()
                };
                write_text(out, &one.value, look);
                out.push_str("</w:p>");
            }
            Node::Table(one) => self.table(one, place, out),
            Node::ThematicBreak(_) => {
                out.push_str(
                    "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" \
                     w:color=\"BFBFBF\"/></w:pBdr></w:pPr></w:p>",
                );
            }
            Node::Html(one) => {
                for line in html_lines(&one.value) {
                    self.paragraph(&line, place, None, out);
                }
            }
            _ => {}
        }
    }

    fn paragraph(&mut self, nodes: &[Node], place: Place, mark: Option<&Mark>, out: &mut String) {
        out.push_str("<w:p>");
        let style = match () {
            _ if place.note => Some("FootnoteText"),
            _ if place.quotes > 0 => Some("Quote"),
            _ if place.lists > 0 => Some("ListParagraph"),
            _ => None,
        };
        paragraph_look(out, style, place, mark);
        if let Some(Mark::Box(ticked)) = mark {
            tick_box(out, *ticked);
        }
        self.inline(nodes, Look::default(), place, out);
        out.push_str("</w:p>");
    }

    fn list(&mut self, list: &List, place: Place, out: &mut String) {
        let level = place.lists.min(LEVELS - 1);
        let number = list.ordered.then(|| {
            self.numbered.push((level, list.start.unwrap_or(1)));
            // Number 1 is every list of points.
            self.numbered.len() + 1
        });
        for (at, item) in list.children.iter().enumerate() {
            let Node::ListItem(item) = item else { continue };
            let inside = Place {
                indent: place.indent + STEP,
                lists: place.lists + 1,
                apart: list.spread || item.spread,
                goes_on: true,
                ..place
            };
            let mark = match (item.checked, number) {
                (Some(ticked), _) => Mark::Box(ticked),
                (None, number) => Mark::Number(number.unwrap_or(1), level),
            };
            let marks =
                |node: &Node| matches!(node, Node::Paragraph(_) | Node::Heading(_) | Node::Math(_));
            if !item.children.first().is_some_and(marks) {
                self.paragraph(&[], inside, Some(&mark), out);
            }
            for (block_at, block) in item.children.iter().enumerate() {
                let last_block = block_at + 1 == item.children.len();
                // What follows a list stands apart from it.
                let ends = match last_block {
                    true => at + 1 == list.children.len() && !place.goes_on,
                    false => matches!(block, Node::List(_)),
                };
                let inside = Place {
                    apart: inside.apart || (ends && marks(block)),
                    goes_on: !ends,
                    ..inside
                };
                let mark = (block_at == 0 && marks(block)).then_some(&mark);
                self.block(block, inside, mark, out);
            }
        }
    }

    fn table(&mut self, table: &Table, place: Place, out: &mut String) {
        let rows: Vec<&[Node]> = table.children.iter().map(children).collect();
        let columns = rows.iter().map(|row| row.len()).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let widths = column_widths(&rows, columns, WIDTH.saturating_sub(place.indent));
        let _ = write!(
            out,
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"{}\" \
             w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout \
             w:type=\"fixed\"/></w:tblPr><w:tblGrid>",
            widths.iter().sum::<u32>(),
            place.indent,
        );
        for width in &widths {
            let _ = write!(out, "<w:gridCol w:w=\"{width}\"/>");
        }
        out.push_str("</w:tblGrid>");
        for (at, row) in rows.iter().enumerate() {
            out.push_str("<w:tr><w:trPr><w:cantSplit/>");
            if at == 0 {
                out.push_str("<w:tblHeader/>");
            }
            out.push_str("</w:trPr>");
            for (column, width) in widths.iter().enumerate() {
                let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/>");
                if at == 0 {
                    out.push_str("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F5\"/>");
                }
                out.push_str("</w:tcPr><w:p><w:pPr><w:spacing w:after=\"0\"/>");
                let side = match table.align.get(column) {
                    Some(AlignKind::Center) => "<w:jc w:val=\"center\"/>",
                    Some(AlignKind::Right) => "<w:jc w:val=\"right\"/>",
                    _ => "",
                };
                let _ = write!(out, "{side}</w:pPr>");
                if let Some(cell) = row.get(column) {
                    let look = Look {
                        bold: at == 0,
                        ..Look::default()
                    };
                    let cell_place = Place {
                        indent: WIDTH.saturating_sub(width.saturating_sub(216)),
                        ..place
                    };
                    self.inline(children(cell), look, cell_place, out);
                }
                out.push_str("</w:p></w:tc>");
            }
            out.push_str("</w:tr>");
        }
        // Word joins two tables with nothing between them, and ends no page with one.
        out.push_str(
            "</w:tbl><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"200\" \
             w:lineRule=\"exact\"/></w:pPr></w:p>",
        );
    }

    fn inline(&mut self, nodes: &[Node], mut look: Look, place: Place, out: &mut String) {
        for node in nodes {
            match node {
                Node::Text(one) => {
                    let value = match std::mem::take(&mut self.quoted) {
                        true => one
                            .value
                            .split_once(']')
                            .map_or("", |(_, rest)| rest.trim_start()),
                        false => &one.value,
                    };
                    write_text(out, &value.replace('\n', " "), look);
                }
                Node::InlineCode(one) => {
                    write_text(out, &one.value, Look { code: true, ..look });
                }
                Node::InlineMath(one) => {
                    write_text(out, &one.value, Look { math: true, ..look });
                }
                Node::Break(_) => out.push_str("<w:r><w:br/></w:r>"),
                Node::Strong(one) => {
                    self.inline(&one.children, Look { bold: true, ..look }, place, out);
                }
                Node::Emphasis(one) => {
                    let look = Look {
                        italic: true,
                        ..look
                    };
                    self.inline(&one.children, look, place, out);
                }
                Node::Delete(one) => {
                    let look = Look {
                        strike: true,
                        ..look
                    };
                    self.inline(&one.children, look, place, out);
                }
                Node::Link(one) => self.link(&one.url, &one.children, look, place, out),
                Node::LinkReference(one) => {
                    let address = self.addresses.get(&one.identifier).cloned();
                    let address = address.unwrap_or_default();
                    self.link(&address, &one.children, look, place, out);
                }
                Node::Image(one) => self.picture(&one.url, &one.alt, None, look, place, out),
                Node::ImageReference(one) => {
                    let address = self.addresses.get(&one.identifier).cloned();
                    let address = address.unwrap_or_default();
                    self.picture(&address, &one.alt, None, look, place, out);
                }
                Node::FootnoteReference(one) => self.footnote(&one.identifier, place, out),
                Node::Html(one) => match html_tag(&one.value) {
                    Some(("br", _)) => out.push_str("<w:r><w:br/></w:r>"),
                    Some(("img", _)) => {
                        let source = html_value(&one.value, "src").unwrap_or_default();
                        let alt = html_value(&one.value, "alt").unwrap_or_default();
                        let wide = html_value(&one.value, "width").and_then(|w| w.parse().ok());
                        self.picture(&source, &alt, wide, look, place, out);
                    }
                    Some((name, open)) => look.html(name, open),
                    None => {}
                },
                other => self.inline(children(other), look, place, out),
            }
        }
    }

    fn link(&mut self, to: &str, text: &[Node], look: Look, place: Place, out: &mut String) {
        let inside = to
            .strip_prefix('#')
            .and_then(|name| self.headings.iter().position(|h| *h == name.to_lowercase()));
        let outside = ["https://", "http://", "mailto:", "tel:"]
            .iter()
            .any(|scheme| to.to_ascii_lowercase().starts_with(scheme));
        // A link in a link is no link, and one to another file of My Space leads nowhere from
        // the file this makes.
        if look.link || (inside.is_none() && !outside) {
            return self.inline(text, look, place, out);
        }
        match inside {
            Some(heading) => {
                let _ = write!(out, "<w:hyperlink w:anchor=\"_heading_{heading}\">");
            }
            None => {
                let id = self.refer("hyperlink", to, true, place);
                let _ = write!(out, "<w:hyperlink r:id=\"{id}\">");
            }
        }
        self.inline(text, Look { link: true, ..look }, place, out);
        out.push_str("</w:hyperlink>");
    }

    /// The id by which the part being written refers to `target`.
    fn refer(&mut self, kind: &'static str, target: &str, outside: bool, place: Place) -> String {
        let all = if place.note {
            &mut self.note_relations
        } else {
            &mut self.relations
        };
        if let Some(known) = all.iter().find(|r| r.kind == kind && r.target == target) {
            return known.id.clone();
        }
        let id = format!("rId{}", all.len() + 1);
        let mut relation = Relation::new(&id, kind, target);
        relation.outside = outside;
        all.push(relation);
        id
    }

    /// Draws the picture `from`, `asked` pixels wide when the document says so.
    fn picture(
        &mut self,
        from: &str,
        alt: &str,
        asked: Option<u32>,
        look: Look,
        place: Place,
        out: &mut String,
    ) {
        let known = match self.pictures.get(from) {
            Some(known) => known.clone(),
            None => {
                let read = (self.read)(from).and_then(|bytes| self.keep_picture(bytes));
                self.pictures.insert(from.to_owned(), read.clone());
                read
            }
        };
        let Some(Picture {
            file,
            width,
            height,
        }) = known
        else {
            let words = if alt.is_empty() { from } else { alt };
            let text = Node::Text(Text {
                value: words.to_owned(),
                position: None,
            });
            return self.link(from, &[text], look, place, out);
        };
        self.drawn += 1;
        let id = self.refer("image", &file, false, place);
        let room = f64::from(WIDTH.saturating_sub(place.indent).max(STEP) * EMU);
        let (wide, high) = (f64::from(width * PIXEL), f64::from(height * PIXEL));
        let asked = asked.map_or(1.0, |asked| f64::from(asked.max(1)) / f64::from(width));
        let fit = (room / wide)
            .min(f64::from(HEIGHT * EMU) * 0.95 / high)
            .min(asked);
        let (wide, high) = ((wide * fit) as u32, (high * fit) as u32);
        let (n, alt) = (self.drawn, escaped(alt));
        let _ = write!(
            out,
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
             <wp:extent cx=\"{wide}\" cy=\"{high}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" \
             descr=\"{alt}\"/><a:graphic xmlns:a=\"{DRAWING}/main\"><a:graphicData \
             uri=\"{DRAWING}/picture\"><pic:pic xmlns:pic=\"{DRAWING}/picture\"><pic:nvPicPr>\
             <pic:cNvPr id=\"{n}\" name=\"Picture {n}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{id}\"/><a:stretch><a:fillRect/></a:stretch>\
             </pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{wide}\" \
             cy=\"{high}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\
             </pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"
        );
    }

    fn keep_picture(&mut self, bytes: Vec<u8>) -> Option<Picture> {
        let (bytes, kind, width, height) = readable(bytes)?;
        let file = format!("media/image{}.{kind}", self.files.len() + 1);
        self.files.push((format!("word/{file}"), bytes));
        Some(Picture {
            file,
            width,
            height,
        })
    }

    fn footnote(&mut self, name: &str, place: Place, out: &mut String) {
        // A footnote of a footnote has nowhere to go.
        if place.note {
            return;
        }
        let number = match self.noted.iter().position(|(known, _)| known == name) {
            Some(at) => at + 1,
            None => {
                let Some(blocks) = self.footnotes.get(name).cloned() else {
                    return;
                };
                self.noted.push((name.to_owned(), String::new()));
                let number = self.noted.len();
                let place = Place {
                    note: true,
                    ..Place::default()
                };
                let mut text = String::new();
                self.blocks(&blocks, place, &mut text);
                let sign = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr>\
                            <w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
                let at = text.find("</w:pPr>").map(|at| at + "</w:pPr>".len());
                match at {
                    Some(at) => text.insert_str(at, sign),
                    None => text = format!("<w:p>{sign}</w:p>"),
                }
                self.noted[number - 1].1 = text;
                number
            }
        };
        let _ = write!(
            out,
            "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr>\
             <w:footnoteReference w:id=\"{number}\"/></w:r>"
        );
    }

    fn finish(mut self, body: &str, text: &str) -> Result<Vec<u8>, String> {
        let spaces = format!(
            "xmlns:w=\"{WORDS}\" xmlns:r=\"{RELATIONS}\" \
             xmlns:wp=\"{DRAWING}/wordprocessingDrawing\" \
             xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
             xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" \
             mc:Ignorable=\"w14\""
        );
        let mut package = Package::new();
        package.relations(
            "",
            &[Relation::new("rId1", "officeDocument", "word/document.xml")],
        )?;
        package.part(
            "word/document.xml",
            "officedocument.wordprocessingml.document.main",
            &format!(
                "<w:document {spaces}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" \
                 w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" \
                 w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>\
                 </w:body></w:document>"
            ),
        )?;
        // The language Word checks the spelling in.
        let vietnamese = |c| matches!(c, 'đ' | 'ơ' | 'ư' | '\u{1ea0}'..='\u{1ef9}');
        let styles = match text.contains(vietnamese) {
            true => STYLES.replace("en-US", "vi-VN"),
            false => STYLES.to_owned(),
        };
        let mut notes = format!(
            "<w:footnotes {spaces}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r>\
             <w:separator/></w:r></w:p></w:footnote><w:footnote w:type=\"continuationSeparator\" \
             w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"
        );
        for (at, (_, text)) in self.noted.iter().enumerate() {
            let _ = write!(notes, "<w:footnote w:id=\"{}\">{text}</w:footnote>", at + 1);
        }
        notes.push_str("</w:footnotes>");
        let settings = format!(
            "<w:settings xmlns:w=\"{WORDS}\"><w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote \
             w:id=\"0\"/></w:footnotePr><w:compat><w:compatSetting w:name=\"compatibilityMode\" \
             w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>\
             </w:settings>"
        );
        for (name, xml) in [
            ("styles", styles),
            ("numbering", self.numbering()),
            ("footnotes", notes),
            ("settings", settings),
        ] {
            let kind = format!("officedocument.wordprocessingml.{name}");
            package.part(&format!("word/{name}.xml"), &kind, &xml)?;
        }
        for name in ["styles", "numbering", "footnotes", "settings"] {
            let id = format!("rId{}", self.relations.len() + 1);
            self.relations
                .push(Relation::new(id, name, format!("{name}.xml")));
        }
        package.relations("word/document.xml", &self.relations)?;
        package.relations("word/footnotes.xml", &self.note_relations)?;
        for (name, bytes) in &self.files {
            package.file(name, bytes)?;
        }
        package.finish()
    }

    /// How lists are marked. Each numbered list counts on its own.
    fn numbering(&self) -> String {
        let mut xml = format!("<w:numbering xmlns:w=\"{WORDS}\">");
        for (id, ordered) in [(0, false), (1, true)] {
            let _ = write!(
                xml,
                "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType \
                 w:val=\"hybridMultilevel\"/>"
            );
            for level in 0..LEVELS {
                let (kind, sign) = match ordered {
                    true => ("decimal", format!("%{}.", level + 1)),
                    false => ("bullet", ["•", "◦", "▪"][level % 3].to_owned()),
                };
                let left = STEP * (level as u32 + 1);
                let _ = write!(
                    xml,
                    "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{kind}\"/>\
                     <w:lvlText w:val=\"{sign}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind \
                     w:left=\"{left}\" w:hanging=\"{STEP}\"/></w:pPr></w:lvl>"
                );
            }
            xml.push_str("</w:abstractNum>");
        }
        xml.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
        for (at, (level, start)) in self.numbered.iter().enumerate() {
            let _ = write!(
                xml,
                "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride \
                 w:ilvl=\"{level}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>",
                at + 2
            );
        }
        xml.push_str("</w:numbering>");
        xml
    }
}

/// What a quote that starts with `[!NOTE]` or the like is called.
fn callout(first: &Node) -> Option<&'static str> {
    let Some(Node::Text(text)) = children(first).first() else {
        return None;
    };
    let mark = text.value.strip_prefix("[!")?.split(']').next()?;
    ["Note", "Tip", "Important", "Warning", "Caution"]
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(mark))
}

/// What stands before the first line of a list's item.
enum Mark {
    /// The list's number in Word, and the level.
    Number(usize, usize),
    Box(bool),
}

fn paragraph_look(out: &mut String, style: Option<&str>, place: Place, mark: Option<&Mark>) {
    out.push_str("<w:pPr>");
    if let Some(style) = style {
        let _ = write!(out, "<w:pStyle w:val=\"{style}\"/>");
    }
    if let Some(Mark::Number(number, level)) = mark {
        let _ = write!(
            out,
            "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{number}\"/></w:numPr>"
        );
    }
    if place.quotes > 0 && style == Some("Quote") {
        out.push_str(
            "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"D4D4D8\"/>\
             </w:pBdr>",
        );
    }
    if matches!(mark, Some(Mark::Box(_))) {
        let _ = write!(
            out,
            "<w:tabs><w:tab w:val=\"left\" w:pos=\"{}\"/></w:tabs>",
            place.indent
        );
    }
    if place.indent > 0 {
        let hanging = match mark {
            Some(_) => format!(" w:hanging=\"{STEP}\""),
            None => String::new(),
        };
        // The gray of code reaches past its text.
        let left = place.indent + if style == Some("Code") { 120 } else { 0 };
        let _ = write!(out, "<w:ind w:left=\"{left}\"{hanging}/>");
    }
    if place.apart && style == Some("ListParagraph") {
        out.push_str("<w:contextualSpacing w:val=\"0\"/>");
    }
    out.push_str("</w:pPr>");
}

/// A box Word lets the reader tick.
fn tick_box(out: &mut String, ticked: bool) {
    let (value, sign) = if ticked { (1, '☒') } else { (0, '☐') };
    let font = "MS Gothic";
    let _ = write!(
        out,
        "<w:sdt><w:sdtPr><w14:checkbox><w14:checked w14:val=\"{value}\"/><w14:checkedState \
         w14:val=\"2612\" w14:font=\"{font}\"/><w14:uncheckedState w14:val=\"2610\" \
         w14:font=\"{font}\"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:rPr><w:rFonts \
         w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:eastAsia=\"{font}\" w:cs=\"{font}\"/></w:rPr>\
         <w:t>{sign}</w:t></w:r></w:sdtContent></w:sdt><w:r><w:tab/></w:r>"
    );
}

/// Writes `text` with its line breaks and tabs.
fn write_text(out: &mut String, text: &str, look: Look) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    look.write(out);
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            out.push_str("<w:br/>");
        }
        for (at, piece) in line.split('\t').enumerate() {
            if at > 0 {
                out.push_str("<w:tab/>");
            }
            if !piece.is_empty() {
                let _ = write!(out, "<w:t xml:space=\"preserve\">{}</w:t>", escaped(piece));
            }
        }
    }
    out.push_str("</w:r>");
}

impl Look {
    fn write(self, out: &mut String) {
        let font = "Cambria Math";
        let fonts = format!("<w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:cs=\"{font}\"/>");
        let height = if self.raised {
            "superscript"
        } else {
            "subscript"
        };
        let height = format!("<w:vertAlign w:val=\"{height}\"/>");
        out.push_str("<w:rPr>");
        // Word reads these in this order only.
        for (is_on, xml) in [
            (self.link, "<w:rStyle w:val=\"Hyperlink\"/>"),
            (self.code && !self.link, "<w:rStyle w:val=\"CodeText\"/>"),
            (self.math, &fonts),
            (self.bold, "<w:b/><w:bCs/>"),
            (self.italic || self.math, "<w:i/><w:iCs/>"),
            (self.strike, "<w:strike/>"),
            (self.marked, "<w:highlight w:val=\"yellow\"/>"),
            (self.underline, "<w:u w:val=\"single\"/>"),
            (self.raised || self.lowered, &height),
        ] {
            if is_on {
                out.push_str(xml);
            }
        }
        out.push_str("</w:rPr>");
    }

    /// Turns on or off what an HTML tag in the text asks for.
    fn html(&mut self, name: &str, open: bool) {
        match name {
            "b" | "strong" => self.bold = open,
            "i" | "em" => self.italic = open,
            "s" | "del" | "strike" => self.strike = open,
            "u" | "ins" => self.underline = open,
            "mark" => self.marked = open,
            "sub" => self.lowered = open,
            "sup" => self.raised = open,
            "code" | "kbd" | "samp" => self.code = open,
            _ => {}
        }
    }
}

/// How wide each column is: as wide as its text, or an even share of the room for those that
/// need more than there is.
fn column_widths(rows: &[&[Node]], columns: usize, room: u32) -> Vec<u32> {
    let mut wanted = vec![STEP * 2; columns];
    for (at, row) in rows.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            // Most letters of 11 points are narrower than this, and a header is bold.
            let letter = if at == 0 { 135 } else { 122 };
            let letters = cell.to_string().chars().count().min(400) as u32;
            wanted[column] = wanted[column].max(letters * letter + 260);
        }
    }
    let mut widths = vec![0; columns];
    let mut open: Vec<usize> = (0..columns).collect();
    let mut left = room;
    while !open.is_empty() {
        let share = left / open.len() as u32;
        let (fits, wide): (Vec<usize>, Vec<usize>) =
            open.iter().partition(|&&column| wanted[column] <= share);
        if fits.is_empty() {
            wide.iter().for_each(|&column| widths[column] = share);
            break;
        }
        for column in fits {
            widths[column] = wanted[column];
            left -= wanted[column];
        }
        open = wide;
    }
    widths
}

/// The picture as Word can show it, upright, with its kind and its size in pixels.
fn readable(bytes: Vec<u8>) -> Option<(Vec<u8>, &'static str, u32, u32)> {
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    let mut decoder = reader.into_decoder().ok()?;
    let ((width, height), turn) = (decoder.dimensions(), decoder.orientation().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let kind = match format {
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        _ => "png",
    };
    let shown = matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif
    );
    if shown && turn == Orientation::NoTransforms {
        drop(decoder);
        return Some((bytes, kind, width, height));
    }
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turn);
    let mut out = Cursor::new(Vec::new());
    let format = ImageFormat::from_extension(kind)?;
    picture.write_to(&mut out, format).ok()?;
    Some((out.into_inner(), kind, picture.width(), picture.height()))
}

/// The name a heading is linked by: its words in small letters, joined by dashes.
fn linked_name(heading: &str) -> String {
    let kept = |c: &char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_');
    let name: String = heading.trim().chars().filter(kept).collect();
    name.to_lowercase().replace(' ', "-")
}

fn is_count(end: &str) -> bool {
    let digits = end.strip_prefix('-').unwrap_or_default();
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// The name of the HTML tag at the start of `text`, and whether it opens.
fn html_tag(text: &str) -> Option<(&str, bool)> {
    let inside = text.strip_prefix('<')?;
    let (inside, open) = match inside.strip_prefix('/') {
        Some(inside) => (inside, false),
        None => (inside, true),
    };
    let end = inside
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inside.len());
    (end > 0).then_some((&inside[..end], open))
}

fn html_value(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}="))? + name.len() + 2;
    let quote = tag[start..].chars().next()?;
    let value = match quote {
        '"' | '\'' => tag[start + 1..].split(quote).next()?,
        _ => tag[start..].split([' ', '>']).next()?,
    };
    Some(decode_entities(value))
}

/// A block of HTML as lines of text and tags: what stays of it in a document.
fn html_lines(html: &str) -> Vec<Vec<Node>> {
    let (mut lines, mut line) = (Vec::new(), Vec::new());
    let mut rest = html;
    while !rest.is_empty() {
        if rest.starts_with("<!--") {
            rest = rest.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        let tag = html_tag(rest);
        let end = match tag {
            Some(_) => rest.find('>').map_or(rest.len(), |at| at + 1),
            None => rest[1..].find('<').map_or(rest.len(), |at| at + 1),
        };
        let (piece, after) = rest.split_at(end);
        rest = after;
        let value = piece.to_owned();
        let position = None;
        match tag {
            Some(("script" | "style", true)) => {
                let close = rest.find("</").unwrap_or(rest.len());
                rest = &rest[close..];
            }
            Some((
                "p" | "div" | "li" | "tr" | "table" | "ul" | "ol" | "details" | "summary" | "h1"
                | "h2" | "h3" | "h4" | "h5" | "h6",
                _,
            )) => lines.push(std::mem::take(&mut line)),
            Some(_) => line.push(Node::Html(Html { value, position })),
            None if value.trim().is_empty() => {}
            None => {
                let value = decode_entities(&value);
                let value = match line.is_empty() {
                    true => value.trim_start().to_owned(),
                    false => value,
                };
                line.push(Node::Text(Text { value, position }));
            }
        }
    }
    lines.push(line);
    lines.retain(|line| !line.is_empty());
    lines
}

#[cfg(test)]
mod tests {
    use super::super::package::part_of;
    use super::*;

    fn picture(name: &str) -> Option<Vec<u8>> {
        let (width, height, format) = match name {
            "wide.png" => (4_000, 1_000, ImageFormat::Png),
            "small.webp" => (40, 20, ImageFormat::WebP),
            _ => return None,
        };
        let mut out = Cursor::new(Vec::new());
        let picture = DynamicImage::new_rgb8(width, height);
        picture.write_to(&mut out, format).unwrap();
        Some(out.into_inner())
    }

    fn word(text: &str) -> Vec<u8> {
        document(None, text, &picture).unwrap()
    }

    fn body(text: &str) -> String {
        part_of(&word(text), "word/document.xml")
    }

    /// The words of each paragraph, with the style it has.
    fn lines(xml: &str) -> Vec<(String, String)> {
        let between = |text: &str, start: &str, end: &str| {
            let rest = text.split_once(start)?.1;
            Some(rest.split_once(end)?.0.to_owned())
        };
        xml.split("<w:p>")
            .skip(1)
            .map(|p| {
                let words = p.split("<w:t").skip(1).filter_map(|t| {
                    let t = t.strip_prefix([' ', '>'])?;
                    let t = t.strip_prefix("xml:space=\"preserve\">").unwrap_or(t);
                    Some(t.split_once("</w:t>")?.0)
                });
                let style = between(p, "<w:pStyle w:val=\"", "\"").unwrap_or_default();
                (style, words.collect())
            })
            .collect()
    }

    fn has(xml: &str, all: &[&str]) {
        for one in all {
            assert!(xml.contains(one), "{one}\n{xml}");
        }
    }

    // Failure cases: Markdown signs stay in the text, headings do not show in Word's outline, or
    // a reader gets the metadata of a document.
    #[test]
    fn a_document_arrives_with_words_own_styles() {
        let text =
            "# Kế hoạch\n\nMột **đậm** và `mã <a>`,\ndòng nối.\n\n> Trích\n\n```\na\n\tb\n```\n";
        let file = document(Some("Tựa & đề"), text, &picture).unwrap();
        let xml = part_of(&file, "word/document.xml");
        let expected = [
            ("Title", "Tựa &amp; đề"),
            ("Heading1", "Kế hoạch"),
            ("", "Một đậm và mã &lt;a&gt;, dòng nối."),
            ("Quote", "Trích"),
            ("Code", "ab"),
        ];
        let expected = expected.map(|(style, words)| (style.to_owned(), words.to_owned()));
        assert_eq!(lines(&xml), expected);
        has(
            &xml,
            &[
                "<w:rPr><w:b/><w:bCs/></w:rPr>",
                "<w:br/><w:tab/>",
                "\"CodeText\"",
            ],
        );
        has(&part_of(&file, "word/styles.xml"), &["w:val=\"vi-VN\""]);
        has(
            &part_of(&word("Hello"), "word/styles.xml"),
            &["w:val=\"en-US\""],
        );
    }

    // Failure cases: the second list goes on counting from the first, a list that starts at 5
    // starts at 1, or a box is not one Word can tick.
    #[test]
    fn lists_count_and_tick_on_their_own() {
        let file = word("1. a\n2. b\n   - c\n\nx\n\n5. d\n\n- [x] e\n- [ ] f\n");
        let xml = part_of(&file, "word/document.xml");
        let mark =
            |level, number| format!("<w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{number}\"/>");
        has(&xml, &[&mark(0, 2), &mark(1, 1), &mark(0, 3)]);
        has(
            &xml,
            &[
                "<w14:checked w14:val=\"1\"/>",
                "<w14:checked w14:val=\"0\"/>",
            ],
        );
        has(
            &part_of(&file, "word/numbering.xml"),
            &["w:numId=\"2\"", "<w:startOverride w:val=\"5\"/>"],
        );
        // Only what follows a list stands apart from it.
        assert_eq!(xml.matches("<w:contextualSpacing w:val=\"0\"/>").count(), 3);
    }

    #[test]
    fn a_table_fits_the_page_and_keeps_its_sides() {
        let long = "chữ ".repeat(60);
        let xml = body(&format!(
            "|a|b|c|\n|:-|-:|:-:|\n|1|{long}|{long}|\n\n|d|\n|-|\n"
        ));
        let widths: Vec<u32> = xml
            .split("<w:gridCol w:w=\"")
            .skip(1)
            .map(|w| w.split('"').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(widths.len(), 4);
        assert!(
            widths[0] < widths[1] && widths[1] == widths[2],
            "{widths:?}"
        );
        assert!((WIDTH - 2..=WIDTH).contains(&widths[..3].iter().sum::<u32>()));
        has(
            &xml,
            &[
                "<w:jc w:val=\"right\"/>",
                "<w:jc w:val=\"center\"/>",
                "<w:tblHeader/>",
            ],
        );
        assert!(xml.contains("</w:tbl><w:p>"), "two tables are not joined");
    }

    // Failure cases: a link to a file of My Space that no one else has, a picture wider than the
    // page, or one kind of picture Word cannot open.
    #[test]
    fn links_and_pictures_work_outside_my_space() {
        let file = word(
            "# Phần một\n\n[a](https://a.b/?c=1&d=2) [b](#phần-một) [c](notes/c.md) [e][e]\n\n\
             ![Rộng](wide.png) ![](small.webp) ![Rộng](wide.png) ![Thiếu](no.png)\n\n\
             [e]: https://e.f\n",
        );
        let xml = part_of(&file, "word/document.xml");
        let links = part_of(&file, "word/_rels/document.xml.rels");
        assert_eq!(xml.matches("<w:hyperlink").count(), 3);
        has(
            &xml,
            &["w:anchor=\"_heading_0\"", "descr=\"Rộng\"", ">Thiếu</w:t>"],
        );
        has(
            &links,
            &[
                "Target=\"https://a.b/?c=1&amp;d=2\" TargetMode=\"External\"",
                "Target=\"https://e.f\"",
                "Target=\"media/image2.png\"",
            ],
        );
        assert!(
            !links.contains("c.md") && !links.contains("image3"),
            "{links}"
        );
        let widest = xml
            .split("<wp:extent cx=\"")
            .skip(1)
            .map(|w| w.split('"').next().unwrap().parse::<u32>().unwrap())
            .max();
        assert_eq!(widest, Some(WIDTH * EMU));
    }

    #[test]
    fn footnotes_go_under_the_page() {
        let file = word("a[^x] b[^y] c[^x]\n\n[^x]: Một\n[^y]: [Hai](https://a.b)\n");
        let xml = part_of(&file, "word/document.xml");
        let notes = part_of(&file, "word/footnotes.xml");
        assert_eq!(xml.matches("<w:footnoteReference w:id=\"1\"/>").count(), 2);
        assert_eq!(lines(&xml).len(), 1);
        has(
            &notes,
            &["w:id=\"2\"", ">Một</w:t>", "<w:hyperlink r:id=\"rId1\""],
        );
        has(
            &part_of(&file, "word/_rels/footnotes.xml.rels"),
            &["https://a.b"],
        );
    }

    #[test]
    fn callouts_and_html_read_as_text() {
        let words = |text: &str| -> Vec<String> {
            lines(&body(text)).into_iter().map(|line| line.1).collect()
        };
        assert_eq!(words("> [!WARNING]\n> Cẩn thận\n"), ["Warning", "Cẩn thận"]);
        assert_eq!(
            words(
                "<details><summary>A &amp; b</summary>\n<p>c <b>d</b></p>\n<!-- e --></details>\n"
            ),
            ["A &amp; b", "c d"]
        );
        assert_eq!(words("H<sub>2</sub>O<br>x"), ["H2Ox"]);
    }
}
