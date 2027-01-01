//! A Word document as text: headings and lists with their marks, tables, notes and comments.

use std::{
    collections::HashMap,
    io::{Read, Seek},
};

use roxmltree::{Document, Node, NodeId};

use crate::{
    INVALID, MAX_DEPTH, Problem, Written, drawing,
    edit::unmarked,
    package::{Links, Package, child, children, is_on, tree, value},
};

pub mod lists;

use lists::Item;
pub(crate) use lists::bullet;

/// The style of this id, then those it is based on: it takes from them what it does not say.
pub fn line_of<'a, 'i>(
    styles: &'a Document<'i>,
    id: Option<&str>,
) -> impl Iterator<Item = Node<'a, 'i>> {
    let named = |id: &str| {
        styles.root_element().children().find(|style| {
            style.tag_name().name() == "style" && value(*style, "styleId") == Some(id)
        })
    };
    std::iter::successors(id.and_then(named), move |style| {
        named(value(child(*style, "basedOn")?, "val")?)
    })
    .take(16)
}

pub(crate) fn read<R: Read + Seek>(
    package: &mut Package<R>,
    out: &mut Written,
) -> Result<(), Problem> {
    let main = package.main("word/document.xml")?;
    let text = package.part(&main)?.ok_or(INVALID)?;
    let document = tree(&text).ok_or(INVALID)?;
    let links = package.links(&main)?;
    let linked = |kind: &str| {
        let of_kind = links.values().filter(|link| link.kind == kind);
        let mut targets: Vec<_> = of_kind.map(|link| link.target.clone()).collect();
        targets.sort();
        targets
    };
    let (headers, footers) = (linked("header"), linked("footer"));
    let notes = [linked("footnotes"), linked("endnotes"), linked("comments")].concat();
    let styles = package.optional(linked("styles").first().map_or("", String::as_str))?;
    let numbering = package.optional(linked("numbering").first().map_or("", String::as_str))?;
    let styles = tree(&styles);
    let marks = match (&styles, tree(&numbering)) {
        (Some(styles), Some(numbering)) => lists::items(&document, styles, &numbering)
            .into_iter()
            .collect(),
        _ => HashMap::new(),
    };
    let mut reader = Reader {
        headings: styles.as_ref().map(headings).unwrap_or_default(),
        marks,
        links,
        package,
        beside: Vec::new(),
    };
    reader.margins("Header", headers, out)?;
    let body = child(document.root_element(), "body").ok_or(INVALID)?;
    reader.blocks(body, out, 0)?;
    reader.marks.clear();
    out.gap();
    reader.margins("Footer", footers, out)?;
    for part in notes {
        reader.notes(&part, out)?;
    }
    Ok(())
}

/// The level of every style that makes a heading.
pub(crate) fn headings(styles: &Document) -> HashMap<String, usize> {
    let all = children(styles.root_element(), "style").filter_map(|style| {
        let id = value(style, "styleId")?;
        let level = line_of(styles, Some(id)).find_map(|style| level(child(style, "pPr")?));
        let named = child(style, "name").and_then(|name| value(name, "val"));
        let title = named.is_some_and(|name| name.eq_ignore_ascii_case("title"));
        Some((id.to_owned(), level.or(title.then_some(0))?))
    });
    all.collect()
}

/// The heading level a paragraph's look gives it, from 0. Level 9 is text.
fn level(look: Node) -> Option<usize> {
    value(child(look, "outlineLvl")?, "val")?.parse().ok()
}

struct Reader<'p, R> {
    headings: HashMap<String, usize>,
    marks: HashMap<NodeId, Item>,
    links: Links,
    package: &'p mut Package<R>,
    /// Text boxes and charts met in a paragraph, which come after it.
    beside: Vec<String>,
}

impl<R: Read + Seek> Reader<'_, R> {
    /// Writes the paragraphs and tables in `node`.
    fn blocks(&mut self, node: Node, out: &mut Written, depth: usize) -> Result<(), Problem> {
        if depth > MAX_DEPTH {
            return Ok(());
        }
        for block in node.children() {
            if out.is_full() {
                break;
            }
            match block.tag_name().name() {
                "p" => self.paragraph(block, out, depth)?,
                "tbl" => self.table(block, out, depth)?,
                "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => {
                    self.blocks(block, out, depth + 1)?;
                }
                "AlternateContent" => {
                    if let Some(shown) = chosen(block) {
                        self.blocks(shown, out, depth + 1)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, node: Node, out: &mut Written, depth: usize) -> Result<(), Problem> {
        let mut text = String::new();
        self.inline(node, &mut text, depth)?;
        let text = text.trim_end();
        let look = child(node, "pPr");
        let style = look.and_then(|look| value(child(look, "pStyle")?, "val"));
        let heading = look
            .and_then(level)
            .or_else(|| self.headings.get(style?).copied())
            .filter(|level| *level < 9);
        if !text.trim().is_empty() {
            let mark = self.marks.get(&node.id());
            let line = match (heading, mark) {
                (Some(level), mark) => {
                    let mark = mark.map_or(String::new(), |item| format!("{} ", item.mark));
                    out.gap();
                    format!("{} {mark}{}", "#".repeat(level + 1), text.trim_start())
                }
                (None, Some(item)) => {
                    let within = "  ".repeat(item.level);
                    format!("{within}{} {}", item.mark, text.trim_start())
                }
                (None, None) => text.to_owned(),
            };
            out.line(&line);
        }
        for beside in std::mem::take(&mut self.beside) {
            out.line(&beside);
        }
        Ok(())
    }

    /// Adds the text in `node` as it reads with every change accepted.
    fn inline(&mut self, node: Node, text: &mut String, depth: usize) -> Result<(), Problem> {
        if depth > MAX_DEPTH {
            return Ok(());
        }
        for part in node.children() {
            match part.tag_name().name() {
                "r" => {
                    let hidden = child(part, "rPr")
                        .and_then(|look| child(look, "vanish"))
                        .is_some_and(|vanish| is_on(value(vanish, "val")));
                    if !hidden {
                        self.run(part, text, depth)?;
                    }
                }
                "hyperlink" => {
                    let mut said = String::new();
                    self.inline(part, &mut said, depth + 1)?;
                    let link = value(part, "id").and_then(|id| self.links.get(id));
                    match link.filter(|link| link.outside && !said.trim().is_empty()) {
                        Some(link)
                            if !unmarked(&said).contains(link.target.trim_end_matches('/')) =>
                        {
                            text.push_str(&format!("[{said}]({})", link.target));
                        }
                        _ => text.push_str(&said),
                    }
                }
                "ins" | "moveTo" | "smartTag" | "sdt" | "sdtContent" | "fldSimple"
                | "customXml" | "bdo" | "dir" => self.inline(part, text, depth + 1)?,
                "oMath" | "oMathPara" => {
                    let math = part.descendants().filter(|t| t.tag_name().name() == "t");
                    text.extend(math.filter_map(|t| t.text()));
                }
                // Text that was deleted or moved away is still in the file.
                _ => {}
            }
        }
        Ok(())
    }

    fn run(&mut self, run: Node, text: &mut String, depth: usize) -> Result<(), Problem> {
        for part in run.children() {
            match part.tag_name().name() {
                "t" => text.push_str(part.text().unwrap_or_default()),
                "tab" | "ptab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                "noBreakHyphen" => text.push('-'),
                "sym" => {
                    let letter = value(part, "char")
                        .and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?));
                    text.extend(letter.map(bullet));
                }
                "footnoteReference" => text.push_str(&mention("", part)),
                "endnoteReference" => text.push_str(&mention("e", part)),
                "commentReference" => text.push_str(&mention("comment ", part)),
                "AlternateContent" if depth < MAX_DEPTH => {
                    if let Some(shown) = chosen(part) {
                        self.run(shown, text, depth + 1)?;
                    }
                }
                "drawing" | "pict" | "object" => self.drawing(part, text, depth)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn drawing(&mut self, node: Node, text: &mut String, depth: usize) -> Result<(), Problem> {
        let boxed = |part: &Node| part.tag_name().name() == "txbxContent";
        let outermost = |part: &Node| {
            let mut within = part.ancestors().skip(1).take_while(|a| a.id() != node.id());
            !within.any(|part| boxed(&part))
        };
        let boxes: Vec<_> = node.descendants().filter(boxed).filter(outermost).collect();
        if boxes.is_empty() {
            match drawing::shown(node, &self.links, self.package)? {
                Some(shown) if shown.contains('\n') => self.beside.push(shown),
                Some(shown) => text.push_str(&shown),
                None => {}
            }
        }
        for each in boxes {
            let before = std::mem::take(&mut self.beside);
            let said = self.within(each, depth)?;
            self.beside = before;
            if !said.is_empty() {
                self.beside.push(said);
            }
        }
        Ok(())
    }

    /// The blocks in `node`, as a text of their own.
    fn within(&mut self, node: Node, depth: usize) -> Result<String, Problem> {
        let mut out = Written::new(usize::MAX);
        self.blocks(node, &mut out, depth + 1)?;
        Ok(out.finish())
    }

    fn table(&mut self, table: Node, out: &mut Written, depth: usize) -> Result<(), Problem> {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut size = 0;
        for row in held(table, "tr") {
            let look = child(row, "trPr");
            if look.is_some_and(|look| child(look, "del").is_some()) {
                continue;
            }
            let number = |look: Option<Node>, name: &str| {
                look.and_then(|look| value(child(look, name)?, "val")?.parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(64)
            };
            let mut cells = vec![String::new(); number(look, "gridBefore")];
            for cell in held(row, "tc") {
                let look = child(cell, "tcPr");
                // The rest of a cell that spans rows is empty.
                let said = self.within(cell, depth)?;
                size += said.len();
                cells.push(said);
                let more = number(look, "gridSpan").saturating_sub(1);
                cells.extend(std::iter::repeat_n(String::new(), more));
            }
            rows.push(cells);
            if size > out.room() {
                break;
            }
        }
        out.gap();
        // One cell is a frame around a text.
        match rows.as_slice() {
            [only] if only.len() == 1 => out.line(&only[0]),
            _ => out.line(&drawing::table(&rows)),
        }
        out.gap();
        Ok(())
    }

    /// The text above or below every page, once however many parts say it.
    fn margins(
        &mut self,
        name: &str,
        parts: Vec<String>,
        out: &mut Written,
    ) -> Result<(), Problem> {
        let mut seen = Vec::new();
        for part in parts {
            let said = self.of_part(&part, |reader, root| reader.within(root, 0))?;
            let said = said.unwrap_or_default().replace('\n', " / ");
            let plain = unmarked(&said).into_owned();
            if !said.is_empty() && !seen.contains(&plain) {
                out.line(&format!("[{name}] {said}"));
                seen.push(plain);
            }
        }
        if !seen.is_empty() {
            out.gap();
        }
        Ok(())
    }

    /// The footnotes, endnotes or comments in a part, by the ids the text mentions them with.
    fn notes(&mut self, part: &str, out: &mut Written) -> Result<(), Problem> {
        let notes = self.of_part(part, |reader, root| {
            let mut notes = Vec::new();
            for note in root.children().filter(Node::is_element) {
                let before = match note.tag_name().name() {
                    // The lines that set notes apart are notes themselves.
                    _ if matches!(value(note, "type"), Some(kind) if kind != "normal") => continue,
                    "footnote" => "",
                    "endnote" => "e",
                    "comment" => "comment ",
                    _ => continue,
                };
                let said = reader.within(note, 0)?;
                let by = value(note, "author").map_or(String::new(), |by| format!("{by}: "));
                if !said.is_empty() {
                    let line = format!("{} {by}{}", mention(before, note), said.trim());
                    notes.push(line);
                }
            }
            Ok(notes.join("\n"))
        })?;
        if let Some(notes) = notes.filter(|notes| !notes.is_empty()) {
            out.gap();
            out.line(&notes);
        }
        Ok(())
    }

    /// Reads another part, whose links are its own.
    fn of_part(
        &mut self,
        part: &str,
        read: impl FnOnce(&mut Self, Node) -> Result<String, Problem>,
    ) -> Result<Option<String>, Problem> {
        let text = self.package.optional(part)?;
        let Some(tree) = tree(&text) else {
            return Ok(None);
        };
        let links = self.package.links(part)?;
        let before = std::mem::replace(&mut self.links, links);
        // Its nodes are numbered like those of the document, whose marks are not for them.
        let marks = std::mem::take(&mut self.marks);
        let said = read(self, tree.root_element());
        (self.links, self.marks) = (before, marks);
        said.map(Some)
    }
}

/// How the text names a note or a comment.
fn mention(before: &str, note: Node) -> String {
    let id = value(note, "id").unwrap_or("?");
    if before == "comment " {
        format!("[comment {id}]")
    } else {
        format!("[^{before}{id}]")
    }
}

/// What a newer Word shows of content that also comes in an older form.
fn chosen<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    child(node, "Choice").or_else(|| child(node, "Fallback"))
}

/// The rows of a table or the cells of a row, also those inside a content control.
pub(crate) fn held<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Vec<Node<'a, 'i>> {
    let mut found = Vec::new();
    let mut open: Vec<_> = node.children().rev().collect();
    while let Some(part) = open.pop() {
        match part.tag_name().name() {
            this if this == name => found.push(part),
            "sdt" | "sdtContent" | "customXml" | "ins" => open.extend(part.children().rev()),
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use crate::text_of;

    const W: &str = "xmlns:w=\"w\" xmlns:r=\"r\" xmlns:m=\"m\"";

    fn says(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn cell(text: &str, look: &str) -> String {
        format!("<w:tc><w:tcPr>{look}</w:tcPr>{}</w:tc>", says(text))
    }

    // Failure cases: the text in a box loses the whole file or comes twice, deleted text is
    // read as if it stood there, tabs and line ends glue words together, and a cell that spans
    // two columns moves the ones after it.
    #[test]
    fn docx_read_extracts_headings_boxes_revisions_tables_links_and_footnotes() {
        let boxed = format!("<w:txbxContent>{}</w:txbxContent>", says("In a box"));
        let body = [
            "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Điều khoản</w:t></w:r></w:p>".to_owned(),
            format!("<w:p><w:r><w:t>Before</w:t><w:tab/><w:t>after</w:t><w:br/><w:t>next</w:t></w:r><w:r><mc:AlternateContent xmlns:mc=\"mc\"><mc:Choice><w:drawing>{boxed}</w:drawing></mc:Choice><mc:Fallback><w:pict>{boxed}</w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"),
            "<w:p><w:ins><w:r><w:t>new </w:t></w:r></w:ins><w:del><w:r><w:delText>old</w:delText></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:hyperlink r:id=\"r1\"><w:r><w:t>site</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id=\"2\"/></w:r></w:p>".to_owned(),
            format!("<w:tbl><w:tr>{}{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
                cell("A", ""), cell("B", ""), cell("C", ""),
                cell("Total", "<w:gridSpan w:val=\"2\"/>"), cell("9", "")),
            "<w:sdt><w:sdtContent><w:p><m:oMath><m:r><m:t>x+1</m:t></m:r></m:oMath></w:p></w:sdtContent></w:sdt>".to_owned(),
        ]
        .concat();
        let link = |id: &str, kind: &str, target: &str| {
            format!("<Relationship Id=\"{id}\" Type=\"http://x/{kind}\" Target=\"{target}\"")
        };
        let links = [
            link("r1", "hyperlink", "https://example.com/") + " TargetMode=\"External\"/>",
            link("r2", "styles", "styles.xml") + "/>",
            link("r3", "footnotes", "footnotes.xml") + "/>",
            link("r4", "header", "header1.xml") + "/>",
            link("r5", "header", "header2.xml") + "/>",
        ];
        let header = format!("<w:hdr {W}>{}</w:hdr>", says("Dino"));
        let found = text_of(&[
            (
                "word/document.xml",
                &format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
            ),
            (
                "word/_rels/document.xml.rels",
                &format!("<Relationships>{}</Relationships>", links.concat()),
            ),
            (
                "word/styles.xml",
                &format!(
                    "<w:styles {W}><w:style w:styleId=\"Heading1\"><w:pPr><w:outlineLvl w:val=\"0\"/></w:pPr></w:style></w:styles>"
                ),
            ),
            (
                "word/footnotes.xml",
                &format!(
                    "<w:footnotes {W}><w:footnote w:id=\"0\" w:type=\"separator\">{}</w:footnote><w:footnote w:id=\"2\">{}</w:footnote></w:footnotes>",
                    says("-"),
                    says("A note")
                ),
            ),
            ("word/header1.xml", &header),
            ("word/header2.xml", &header),
        ]);
        assert_eq!(
            found,
            "[Header] Dino\n\n# Điều khoản\nBefore\tafter\nnext\nIn a box\n\
             new [site](https://example.com/)[^2]\n\n\
             | A | B | C |\n| --- | --- | --- |\n| Total |  | 9 |\n\n\
             x+1\n\n[^2] A note"
        );
    }

    // Failure case: a file of a few hundred bytes with tables in tables ends the app.
    #[test]
    fn docx_read_skips_excessively_nested_tables_without_stack_overflow() {
        let (open, close) = ("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>");
        let body = format!(
            "{}{}{}{}",
            says("Seen"),
            open.repeat(5000),
            says("deep"),
            close.repeat(5000)
        );
        let found = text_of(&[(
            "word/document.xml",
            &format!("<w:document {W}><w:body>{body}</w:body></w:document>"),
        )]);
        assert_eq!(found, "Seen");
    }
}
