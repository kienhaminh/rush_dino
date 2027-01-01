//! A presentation, slide by slide, with what the speaker's notes and the comments say.

use std::io::{Read, Seek};

use roxmltree::Node;

use crate::{
    Problem, Written, drawing,
    package::{Links, Package, child, children, is_on, tree, value},
};

/// Writes every slide in the order they are shown. Gives how many there are.
pub(crate) fn read<R: Read + Seek>(
    package: &mut Package<R>,
    out: &mut Written,
) -> Result<u32, Problem> {
    let slides = in_order(package)?;
    let count = slides.len();
    for (index, name) in slides.iter().enumerate() {
        if out.is_full() {
            break;
        }
        let number = index + 1;
        let text = package.optional(name)?;
        let Some(tree) = tree(&text) else {
            out.line(&format!("--- Slide {number} of {count} ---"));
            out.line("[This slide is damaged and cannot be read]");
            continue;
        };
        let slide = tree.root_element();
        let hidden = if is_on(slide.attribute("show")) {
            ""
        } else {
            " (hidden)"
        };
        out.line(&format!("--- Slide {number} of {count}{hidden} ---"));
        let links = package.links(name)?;
        if let Some(shapes) = child(slide, "cSld").and_then(|data| child(data, "spTree")) {
            write(shapes, &links, package, out, 0)?;
        }
        let beside = |kind: &str| {
            let of_kind = links.values().filter(|link| link.kind == kind);
            of_kind.map(|link| link.target.clone()).collect::<Vec<_>>()
        };
        for notes in beside("notesSlide") {
            let text = package.optional(&notes)?;
            let said = crate::package::tree(&text).map(|tree| notes_of(tree.root_element()));
            if let Some(said) = said.filter(|said| !said.is_empty()) {
                out.line(&format!("[Notes]\n{said}"));
            }
        }
        for comments in beside("comments") {
            let text = package.optional(&comments)?;
            let Some(tree) = crate::package::tree(&text) else {
                continue;
            };
            let all = tree.root_element().descendants();
            for comment in all.filter(|part| part.tag_name().name() == "cm") {
                let said = child(comment, "text")
                    .and_then(|text| text.text().map(str::to_owned))
                    .or_else(|| child(comment, "txBody").map(drawing::paragraphs))
                    .unwrap_or_default();
                if !said.trim().is_empty() {
                    out.line(&format!("[Comment] {}", said.trim()));
                }
            }
        }
        out.gap();
    }
    Ok(count as u32)
}

/// The slides' parts as the presentation lists them; without a list, by their numbers.
pub(crate) fn in_order<R: Read + Seek>(package: &mut Package<R>) -> Result<Vec<String>, Problem> {
    let list = package.main("ppt/presentation.xml")?;
    let text = package.optional(&list)?;
    let links = package.links(&list)?;
    let listed: Vec<_> = tree(&text)
        .and_then(|tree| {
            let list = child(tree.root_element(), "sldIdLst")?;
            let ids = children(list, "sldId").filter_map(|slide| {
                // Its `id` without a namespace is a number of its own.
                let id = slide
                    .attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_some())?;
                Some(links.get(id.value())?.target.clone())
            });
            Some(ids.collect())
        })
        .unwrap_or_default();
    if listed.is_empty() {
        return Ok(package.names("ppt/slides/slide"));
    }
    Ok(listed)
}

/// What the shapes say, one after the other as they were put on the slide.
fn write<R: Read + Seek>(
    shapes: Node,
    links: &Links,
    package: &mut Package<R>,
    out: &mut Written,
    depth: usize,
) -> Result<(), Problem> {
    if depth > crate::MAX_DEPTH {
        return Ok(());
    }
    for shape in shapes.children() {
        match shape.tag_name().name() {
            "sp" => {
                // The slide's own number is no part of what it says.
                let number = shape.descendants().any(|part| {
                    part.tag_name().name() == "ph" && part.attribute("type") == Some("sldNum")
                });
                if let Some(body) = child(shape, "txBody").filter(|_| !number) {
                    let said = lines(body);
                    if !said.is_empty() {
                        out.line(&said);
                    }
                }
            }
            "grpSp" => write(shape, links, package, out, depth + 1)?,
            "AlternateContent" => {
                let shown = child(shape, "Choice").or_else(|| child(shape, "Fallback"));
                if let Some(shown) = shown {
                    write(shown, links, package, out, depth + 1)?;
                }
            }
            "graphicFrame" | "pic" => {
                let table = shape
                    .descendants()
                    .find(|part| part.tag_name().name() == "tbl");
                if let Some(table) = table {
                    let rows: Vec<Vec<String>> = children(table, "tr")
                        .map(|row| children(row, "tc").map(drawing::paragraphs).collect())
                        .collect();
                    out.line(&drawing::table(&rows));
                } else if let Some(shown) = drawing::shown(shape, links, package)? {
                    out.line(&shown);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The paragraphs of a shape, those of a lower level further in.
fn lines(body: Node) -> String {
    let lines = children(body, "p").filter_map(|paragraph| {
        let level = child(paragraph, "pPr")
            .and_then(|look| value(look, "lvl")?.parse::<usize>().ok())
            .unwrap_or(0)
            .min(8);
        let text = drawing::paragraph(paragraph);
        let text = text.trim_end();
        (!text.trim().is_empty()).then(|| match level {
            0 => text.to_owned(),
            level => format!("{}- {}", "  ".repeat(level - 1), text.trim_start()),
        })
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// What the notes page says beside the picture of its slide and its number.
fn notes_of(page: Node) -> String {
    let shapes = page
        .descendants()
        .filter(|part| part.tag_name().name() == "sp")
        .filter(|shape| {
            let holder = shape
                .descendants()
                .find(|part| part.tag_name().name() == "ph");
            holder.is_some_and(|holder| holder.attribute("type") == Some("body"))
        });
    let said = shapes.filter_map(|shape| child(shape, "txBody")).map(lines);
    said.collect::<Vec<_>>().join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use crate::text_of;

    fn slide(shapes: &str, more: &str) -> String {
        format!(
            "<p:sld xmlns:p=\"p\" xmlns:a=\"a\" xmlns:r=\"r\"{more}><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"
        )
    }

    fn links(links: &[(&str, &str, &str)]) -> String {
        let links = links.iter().map(|(id, kind, target)| {
            format!("<Relationship Id=\"{id}\" Type=\"http://x/{kind}\" Target=\"{target}\"/>")
        });
        format!(
            "<Relationships>{}</Relationships>",
            links.collect::<String>()
        )
    }

    fn says(text: &str) -> String {
        format!("<a:p><a:r><a:t>{text}</a:t></a:r></a:p>")
    }

    // Failure cases: slides come in the order they were made, a hidden slide or the speaker's
    // notes go unsaid, a table or a chart is missing, or each picture behind a slide is told of.
    #[test]
    fn pptx_read_preserves_slide_order_hidden_state_tables_charts_and_notes() {
        let sub = "<a:p><a:pPr lvl=\"1\"/><a:r><a:t>Under it</a:t></a:r></a:p>";
        let text = |body: &str| format!("<p:sp><p:txBody>{body}</p:txBody></p:sp>");
        let number = "<p:sp><p:nvSpPr><p:nvPr><p:ph type=\"sldNum\"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>99</a:t></a:r></a:p></p:txBody></p:sp>";
        let cells = |row: [&str; 2]| {
            let cells = row.map(|cell| format!("<a:tc><a:txBody>{}</a:txBody></a:tc>", says(cell)));
            format!("<a:tr>{}</a:tr>", cells.concat())
        };
        let table = format!(
            "<p:graphicFrame><a:tbl>{}{}</a:tbl></p:graphicFrame>",
            cells(["Khoản", "Giá"]),
            cells(["A|B", "5"])
        );
        let picture = |look: &str| {
            format!("<p:pic><p:nvPicPr><p:cNvPr id=\"4\">{look}</p:cNvPr></p:nvPicPr></p:pic>")
        };
        let pictures = picture("<a:ext><adec:decorative xmlns:adec=\"d\" val=\"1\"/></a:ext>")
            + &picture("<a:ext><adec:decorative xmlns:adec=\"d\" val=\"0\"/></a:ext>");
        let first = slide(
            &format!(
                "{pictures}{}{number}<p:grpSp>{table}</p:grpSp>",
                text(&(says("Kế hoạch") + sub))
            ),
            "",
        );
        let second = slide(
            "<p:graphicFrame><c:chart xmlns:c=\"c\" r:id=\"r1\"/></p:graphicFrame>",
            " show=\"0\"",
        );
        let points = |name: &str, points: [&str; 2]| {
            let points =
                [0, 1].map(|at| format!("<c:pt idx=\"{at}\"><c:v>{}</c:v></c:pt>", points[at]));
            format!("<c:{name}>{}</c:{name}>", points.concat())
        };
        let chart = format!(
            "<c:chartSpace xmlns:c=\"c\" xmlns:a=\"a\"><c:chart><c:title>{}</c:title><c:plotArea><c:layout/><c:pieChart><c:ser><c:tx><c:v>Triệu</c:v></c:tx>{}{}</c:ser></c:pieChart></c:plotArea></c:chart></c:chartSpace>",
            says("Doanh thu"),
            points("cat", ["T1", "T2"]),
            points("val", ["120", "0.30000000000000004"]),
        );
        let notes = format!(
            "<p:notes xmlns:p=\"p\" xmlns:a=\"a\"><p:sp><p:nvPr><p:ph type=\"body\"/></p:nvPr><p:txBody>{}</p:txBody></p:sp></p:notes>",
            says("Nói chậm")
        );
        let found = text_of(&[
            (
                "ppt/presentation.xml",
                "<p:presentation xmlns:p=\"p\" xmlns:r=\"r\"><p:sldIdLst><p:sldId id=\"300\" r:id=\"r8\"/><p:sldId id=\"256\" r:id=\"r9\"/></p:sldIdLst></p:presentation>",
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                &links(&[
                    ("r9", "slide", "slides/slide1.xml"),
                    ("r8", "slide", "slides/slide2.xml"),
                ]),
            ),
            ("ppt/slides/slide2.xml", &first),
            (
                "ppt/slides/_rels/slide2.xml.rels",
                &links(&[("r1", "notesSlide", "../notesSlides/notesSlide1.xml")]),
            ),
            ("ppt/notesSlides/notesSlide1.xml", &notes),
            ("ppt/slides/slide1.xml", &second),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                &links(&[("r1", "chart", "/ppt/charts/chart1.xml")]),
            ),
            ("ppt/charts/chart1.xml", &chart),
        ]);
        assert_eq!(
            found,
            "--- Slide 1 of 2 ---\n[Picture]\nKế hoạch\n- Under it\n\
             | Khoản | Giá |\n| --- | --- |\n| A\\|B | 5 |\n\
             [Notes]\nNói chậm\n\n\
             --- Slide 2 of 2 (hidden) ---\n[Chart, pie: Doanh thu]\n\
             |  | Triệu |\n| --- | --- |\n| T1 | 120 |\n| T2 | 0.3 |"
        );
    }
}
