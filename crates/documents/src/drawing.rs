//! What tables, charts and pictures are written as, in every kind of Office file.

use std::io::{Read, Seek};

use roxmltree::Node;

use crate::{
    package::{child, children, tree, value, Links, Package},
    Problem,
};

/// Points of a chart that are written; a longer series says how many it has.
const MAX_POINTS: usize = 200;

/// A Markdown table. The first row is its head.
pub(crate) fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = String::new();
    for (at, row) in rows.iter().enumerate() {
        for column in 0..columns {
            let cell = row.get(column).map_or("", String::as_str);
            out.push_str("| ");
            out.push_str(&in_cell(cell));
            out.push(' ');
        }
        out.push_str("|\n");
        if at == 0 {
            out.push_str(&"| --- ".repeat(columns));
            out.push_str("|\n");
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn in_cell(text: &str) -> String {
    text.trim()
        .replace('|', "\\|")
        .replace("\r\n", "\n")
        .replace('\n', "<br>")
        .replace('\t', " ")
}

/// What a frame that holds no text itself shows: a chart, a diagram or a picture.
pub(crate) fn shown<R: Read + Seek>(
    node: Node,
    links: &Links,
    package: &mut Package<R>,
) -> Result<Option<String>, Problem> {
    for part in node.descendants() {
        let link = match part.tag_name().name() {
            "chart" => value(part, "id"),
            // A diagram names its text, layout, style and colors.
            "relIds" => value(part, "dm"),
            _ => None,
        };
        let Some(link) = link.and_then(|id| links.get(id)) else {
            continue;
        };
        let text = package.optional(&link.target)?;
        let Some(tree) = tree(&text) else { continue };
        let root = tree.root_element();
        return Ok(match link.kind.as_str() {
            "chart" | "chartEx" => Some(chart(root)),
            _ => diagram(root),
        });
    }
    let has = |names: [&str; 2]| {
        let mut parts = node.descendants();
        parts.any(|part| names.contains(&part.tag_name().name()))
    };
    // One that is there for its look alone says nothing.
    let looks = node
        .descendants()
        .filter(|part| part.tag_name().name() == "decorative")
        .any(|part| value(part, "val").is_some_and(|val| matches!(val, "1" | "true")));
    Ok((has(["pic", "imagedata"]) && !looks).then(|| picture(node)))
}

/// A picture as what its author says of it, which is often nothing.
fn picture(node: Node) -> String {
    let says = node
        .descendants()
        .filter(|part| matches!(part.tag_name().name(), "docPr" | "cNvPr" | "imagedata"))
        .find_map(|part| value(part, "descr").or_else(|| value(part, "title")))
        .map(|says| says.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|says| !says.is_empty());
    match says {
        Some(says) => format!("[Picture: {says}]"),
        None => "[Picture]".into(),
    }
}

/// The text of a drawing's paragraph, without the pieces that are not text.
pub(crate) fn paragraph(node: Node) -> String {
    let mut out = String::new();
    for run in node.children() {
        match run.tag_name().name() {
            "br" => out.push('\n'),
            "tab" => out.push('\t'),
            "r" | "fld" => {
                for text in children(run, "t") {
                    out.push_str(text.text().unwrap_or_default());
                }
            }
            _ => {
                let math = run.descendants().filter(|t| t.tag_name().name() == "t");
                out.extend(math.filter_map(|t| t.text()));
            }
        }
    }
    out
}

/// Every paragraph below `node`, a line each.
pub(crate) fn paragraphs(node: Node) -> String {
    let lines: Vec<_> = node
        .descendants()
        .filter(|part| part.tag_name().name() == "p" && child(*part, "r").is_some())
        .map(paragraph)
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines.join("\n")
}

fn diagram(root: Node) -> Option<String> {
    let points = root
        .descendants()
        .filter(|part| part.tag_name().name() == "pt")
        .map(paragraphs)
        .filter(|text| !text.is_empty())
        .map(|text| format!("- {}", text.replace('\n', " ")));
    let points: Vec<_> = points.collect();
    (!points.is_empty()).then(|| format!("[Diagram]\n{}", points.join("\n")))
}

/// What a chart is and is called.
pub(crate) fn chart_name(root: Node) -> String {
    let named = |name: &str| {
        root.descendants()
            .find(|part| part.tag_name().name() == name)
    };
    let title = named("title").map(paragraphs).unwrap_or_default();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let kind = named("plotArea")
        .and_then(|area| {
            let names = area.children().map(|part| part.tag_name().name());
            names.filter_map(|name| name.strip_suffix("Chart")).next()
        })
        .unwrap_or_default();
    let mut head = format!("[Chart{}{kind}", if kind.is_empty() { "" } else { ", " });
    if !title.is_empty() {
        head.push_str(": ");
        head.push_str(&title);
    }
    head.push(']');
    head
}

/// A chart as the table behind it: a row for each category, a column for each series.
fn chart(root: Node) -> String {
    let head = chart_name(root);
    let series: Vec<_> = root
        .descendants()
        .filter(|part| part.tag_name().name() == "ser")
        .collect();
    let points = |series: Node, names: [&str; 2]| -> Vec<(usize, String)> {
        let Some(from) = names.iter().find_map(|name| child(series, name)) else {
            return Vec::new();
        };
        let points = from.descendants().filter(|p| p.tag_name().name() == "pt");
        points
            .filter_map(|point| {
                let at = value(point, "idx")?.parse().ok()?;
                Some((at, child(point, "v")?.text()?.to_owned()))
            })
            .collect()
    };
    let Some(categories) = series.first().map(|first| points(*first, ["cat", "xVal"])) else {
        return head;
    };
    let mut rows = vec![vec![String::new()]];
    let of_row = |rows: &mut Vec<Vec<String>>, at: usize, column: usize, text: String| {
        if at >= MAX_POINTS {
            return;
        }
        if rows.len() < at + 2 {
            rows.resize(at + 2, Vec::new());
        }
        let row = &mut rows[at + 1];
        if row.len() <= column {
            row.resize(column + 1, String::new());
        }
        row[column] = text;
    };
    let mut most = 0;
    for (at, text) in categories {
        most = most.max(at + 1);
        of_row(&mut rows, at, 0, text);
    }
    for (column, series) in series.iter().enumerate() {
        let name = child(*series, "tx")
            .and_then(|tx| tx.descendants().find(|v| v.tag_name().name() == "v"))
            .and_then(|name| name.text());
        rows[0].push(name.unwrap_or_default().to_owned());
        for (at, text) in points(*series, ["val", "yVal"]) {
            most = most.max(at + 1);
            of_row(
                &mut rows,
                at,
                column + 1,
                crate::workbook::plain_number(&text),
            );
        }
    }
    if rows.len() < 2 {
        return head;
    }
    let mut out = format!("{head}\n{}", table(&rows));
    if most > MAX_POINTS {
        out.push_str(&format!("\n[{} more points]", most - MAX_POINTS));
    }
    out
}
