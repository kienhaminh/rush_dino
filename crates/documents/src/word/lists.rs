//! The marks and indents of a letter's lists, which Word counts and a file only describes.

use std::collections::HashMap;

use roxmltree::{Document, Node, NodeId};
use serde::Serialize;

use super::line_of;
use crate::package::{child, value};

/// Word has nine levels.
const LEVELS: usize = 9;

/// One paragraph of a list, in points.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub mark: String,
    pub left: f32,
    /// How far the first line, which starts with the mark, is from the others.
    pub first: f32,
    /// Whether the next paragraph follows without the room between paragraphs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub close: bool,
    #[serde(skip)]
    pub level: usize,
}

/// One level of a list, as the file defines it.
#[derive(Debug, Default, Clone)]
struct Level {
    start: u32,
    format: String,
    text: String,
    /// The heading or other style that numbers itself with this level.
    style: Option<String>,
    left: Option<f32>,
    first: Option<f32>,
}

/// A list by the id its paragraphs name, and the definition it counts along with.
struct List {
    counted_by: String,
    levels: Vec<Level>,
    /// The levels that start again where this list first comes up.
    restarts: Vec<usize>,
}

/// Every paragraph of a list, in the document's order.
pub fn items(document: &Document, styles: &Document, numbering: &Document) -> Vec<(NodeId, Item)> {
    let lists = lists(numbering);
    let mut counts: HashMap<&str, [Option<u32>; LEVELS]> = HashMap::new();
    let mut begun: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    let paragraphs = document
        .descendants()
        .filter(|node| node.tag_name().name() == "p");
    for paragraph in paragraphs {
        let own = child(paragraph, "pPr");
        let style = own.and_then(|look| value(child(look, "pStyle")?, "val"));
        let line: Vec<_> = line_of(styles, style)
            .filter_map(|style| child(style, "pPr"))
            .collect();
        let named = |look: Node| {
            let number = child(look, "numPr")?;
            let level = child(number, "ilvl").and_then(|level| value(level, "val")?.parse().ok());
            Some((value(child(number, "numId")?, "val")?.to_owned(), level))
        };
        let direct = own.and_then(named);
        let by_style = direct.is_none();
        let Some((id, level)) = direct.or_else(|| line.iter().find_map(|look| named(*look))) else {
            continue;
        };
        let Some((id, list)) = lists.get_key_value(id.as_str()) else {
            continue;
        };
        let level: usize = level
            .or_else(|| {
                list.levels
                    .iter()
                    .position(|level| level.style.as_deref() == style)
            })
            .unwrap_or(0);
        let Some(look) = list.levels.get(level) else {
            continue;
        };
        let count = counts.entry(&list.counted_by).or_default();
        if !begun.contains(&id.as_str()) {
            begun.push(id);
            for level in &list.restarts {
                count[*level] = None;
            }
        }
        count[level] = Some(count[level].map_or(look.start, |now| now + 1));
        count[level + 1..].fill(None);

        // What the paragraph says wins, then its list; a list that a style names gives way to it.
        let of_style = line.iter().find_map(|look| indent(*look));
        let of_list = (look.left, look.first);
        let (first_choice, then) = if by_style {
            (of_style.unwrap_or_default(), of_list)
        } else {
            (of_list, of_style.unwrap_or_default())
        };
        let said = own.and_then(indent).unwrap_or_default();
        let close = own
            .into_iter()
            .chain(line.iter().copied())
            .find_map(|look| child(look, "contextualSpacing"))
            .is_some_and(|close| !matches!(value(close, "val"), Some("0" | "false")));
        let next = paragraph.next_siblings().skip(1).find(Node::is_element);
        let next_style = next
            .filter(|next| next.tag_name().name() == "p")
            .map(|next| child(next, "pPr").and_then(|look| value(child(look, "pStyle")?, "val")));
        let item = Item {
            mark: mark(&list.levels, level, count),
            left: said.0.or(first_choice.0).or(then.0).unwrap_or(0.0),
            first: said.1.or(first_choice.1).or(then.1).unwrap_or(0.0),
            close: close && next_style == Some(style),
            level,
        };
        found.push((paragraph.id(), item));
    }
    found
}

/// The left indent and that of the first line, in points; Word counts in twentieths.
fn indent(look: Node) -> Option<(Option<f32>, Option<f32>)> {
    let indent = child(look, "ind")?;
    let points = |name: &str| Some(value(indent, name)?.parse::<f32>().ok()? / 20.0);
    Some((
        points("left").or_else(|| points("start")),
        points("hanging")
            .map(|hanging| -hanging)
            .or_else(|| points("firstLine")),
    ))
}

fn lists(numbering: &Document) -> HashMap<String, List> {
    let all = |name: &'static str| {
        numbering
            .root_element()
            .children()
            .filter(move |node| node.tag_name().name() == name)
    };
    let of = |node: Node, name: &str| Some(value(child(node, name)?, "val")?.to_owned());
    let level = |node: Node| {
        let (left, first) = child(node, "pPr").and_then(indent).unwrap_or_default();
        Level {
            start: of(node, "start")
                .and_then(|start| start.parse().ok())
                .unwrap_or(1),
            format: of(node, "numFmt").unwrap_or_default(),
            text: of(node, "lvlText").unwrap_or_default(),
            style: of(node, "pStyle"),
            left,
            first,
        }
    };
    let at = |node: Node| -> Option<usize> {
        value(node, "ilvl")?.parse().ok().filter(|at| *at < LEVELS)
    };
    let mut defined = HashMap::new();
    for definition in all("abstractNum") {
        let mut levels = vec![Level::default(); LEVELS];
        for node in definition
            .children()
            .filter(|node| node.tag_name().name() == "lvl")
        {
            if let Some(at) = at(node) {
                levels[at] = level(node);
            }
        }
        if let Some(id) = value(definition, "abstractNumId") {
            defined.insert(id.to_owned(), levels);
        }
    }
    all("num")
        .filter_map(|list| {
            let id = value(list, "numId")?.to_owned();
            let counted_by = of(list, "abstractNumId")?;
            let mut levels = defined.get(&counted_by)?.clone();
            let mut restarts = Vec::new();
            for other in list
                .children()
                .filter(|node| node.tag_name().name() == "lvlOverride")
            {
                let Some(at) = at(other) else { continue };
                if let Some(node) = child(other, "lvl") {
                    levels[at] = level(node);
                }
                let start = of(other, "startOverride").and_then(|start| start.parse().ok());
                if let Some(start) = start {
                    levels[at].start = start;
                    restarts.push(at);
                }
            }
            let list = List {
                counted_by,
                levels,
                restarts,
            };
            Some((id, list))
        })
        .collect()
}

/// The mark of a paragraph at `level`, such as "•", "2.1." or "c)".
fn mark(levels: &[Level], level: usize, count: &[Option<u32>; LEVELS]) -> String {
    let look = &levels[level];
    if look.format == "bullet" {
        return look.text.chars().map(bullet).collect();
    }
    let mut mark = String::new();
    let mut text = look.text.chars().peekable();
    while let Some(letter) = text.next() {
        // "%2" is the number of the second level.
        let of = (letter == '%')
            .then(|| text.peek().and_then(|digit| digit.to_digit(10)))
            .flatten()
            .and_then(|digit| (digit as usize).checked_sub(1))
            .filter(|of| *of < LEVELS);
        let Some(of) = of else {
            mark.push(letter);
            continue;
        };
        text.next();
        let number = count[of].unwrap_or(levels[of].start);
        mark.push_str(&written(number, &levels[of].format));
    }
    mark
}

fn written(number: u32, format: &str) -> String {
    match format {
        "none" => String::new(),
        "decimalZero" => format!("{number:02}"),
        "lowerLetter" => letters(number),
        "upperLetter" => letters(number).to_uppercase(),
        "lowerRoman" => roman(number).to_lowercase(),
        "upperRoman" => roman(number),
        _ => number.to_string(),
    }
}

/// a to z, then aa, bb and on, as Word counts.
fn letters(number: u32) -> String {
    let Some(at) = number.checked_sub(1) else {
        return "0".into();
    };
    let letter = char::from(b'a' + (at % 26) as u8);
    std::iter::repeat_n(letter, (at / 26 + 1).min(30) as usize).collect()
}

fn roman(mut number: u32) -> String {
    const PARTS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if !(1..4000).contains(&number) {
        return number.to_string();
    }
    let mut text = String::new();
    for (worth, part) in PARTS {
        while number >= worth {
            text.push_str(part);
            number -= worth;
        }
    }
    text
}

/// Word takes its bullets from the symbol fonts, whose letters mean nothing in another font.
pub(crate) fn bullet(letter: char) -> char {
    match letter {
        '\u{f0a7}' | '\u{f06e}' => '▪',
        '\u{f0d8}' => '➢',
        '\u{f0fc}' => '✓',
        '\u{f076}' => '❖',
        '\u{f0a8}' | '\u{f071}' => '❑',
        '\u{f0e0}' | '\u{f0e8}' => '→',
        '\u{f02d}' | '\u{f0be}' => '–',
        '\u{e000}'..='\u{f8ff}' | '·' => '•',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

    fn level(at: usize, format: &str, text: &str, more: &str) -> String {
        format!(
            "<w:lvl w:ilvl=\"{at}\"><w:start w:val=\"1\"/>{more}<w:numFmt w:val=\"{format}\"/>\
             <w:lvlText w:val=\"{text}\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            720 * (at + 1)
        )
    }

    /// The lists of a document with these paragraphs, each its properties.
    fn found(paragraphs: &[&str]) -> Vec<Item> {
        let list = |id: usize, levels: &str| {
            format!("<w:abstractNum w:abstractNumId=\"{id}\">{levels}</w:abstractNum>")
        };
        let numbering = format!(
            "<w:numbering {W}>{}{}{}\
             <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
             <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
             <w:num w:numId=\"3\"><w:abstractNumId w:val=\"0\"/><w:lvlOverride w:ilvl=\"0\">\
             <w:startOverride w:val=\"5\"/></w:lvlOverride></w:num>\
             <w:num w:numId=\"4\"><w:abstractNumId w:val=\"2\"/></w:num>\
             <w:num w:numId=\"5\"><w:abstractNumId w:val=\"0\"/><w:lvlOverride w:ilvl=\"2\">\
             <w:startOverride w:val=\"1\"/></w:lvlOverride></w:num></w:numbering>",
            list(
                0,
                &[
                    level(0, "decimal", "%1.", ""),
                    level(1, "decimal", "%1.%2.", ""),
                    level(2, "lowerRoman", "%3)", ""),
                ]
                .concat()
            ),
            list(1, &level(0, "bullet", "\u{f0b7}", "")),
            list(
                2,
                &[
                    level(0, "decimal", "Điều %1.", ""),
                    level(1, "lowerLetter", "%2)", "<w:pStyle w:val=\"Clause\"/>"),
                ]
                .concat()
            ),
        );
        let styles = format!(
            "<w:styles {W}>\
             <w:style w:styleId=\"ListParagraph\"><w:pPr><w:ind w:left=\"720\"/><w:contextualSpacing/></w:pPr></w:style>\
             <w:style w:styleId=\"Article\"><w:pPr><w:numPr><w:numId w:val=\"4\"/></w:numPr><w:ind w:left=\"0\" w:firstLine=\"0\"/></w:pPr></w:style>\
             <w:style w:styleId=\"Clause\"><w:basedOn w:val=\"Article\"/><w:pPr><w:ind w:left=\"400\"/></w:pPr></w:style>\
             </w:styles>"
        );
        let body: String = paragraphs
            .iter()
            .map(|look| format!("<w:p><w:pPr>{look}</w:pPr><w:r><w:t>x</w:t></w:r></w:p>"))
            .collect();
        let document = format!("<w:document {W}><w:body>{body}</w:body></w:document>");
        items(
            &Document::parse(&document).unwrap(),
            &Document::parse(&styles).unwrap(),
            &Document::parse(&numbering).unwrap(),
        )
        .into_iter()
        .map(|(_, item)| item)
        .collect()
    }

    fn at(list: usize, level: usize) -> String {
        format!(
            "<w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{list}\"/></w:numPr>"
        )
    }

    // Failure cases: a second level stands under the first, a sub-level counts on after a new
    // item, and a list that starts again goes on from the last.
    #[test]
    fn a_list_counts_and_indents_by_level() {
        let looks = [
            at(1, 0),
            at(1, 1),
            at(1, 1),
            at(1, 2),
            String::new(),
            at(1, 0),
            at(1, 1),
            at(2, 0),
            at(3, 0),
            at(3, 0),
            at(9, 0),
            at(0, 0),
        ];
        let looks: Vec<_> = looks.iter().map(String::as_str).collect();
        let found = found(&looks);
        let marks: Vec<_> = found.iter().map(|item| item.mark.as_str()).collect();
        assert_eq!(
            marks,
            ["1.", "1.1.", "1.2.", "i)", "2.", "2.1.", "•", "5.", "6."]
        );
        let lefts: Vec<_> = found.iter().map(|item| (item.left, item.first)).collect();
        assert_eq!(
            lefts[..4],
            [(36.0, -18.0), (72.0, -18.0), (72.0, -18.0), (108.0, -18.0)]
        );
        // The paragraph after the fourth is of another style: the room between them stays.
        let close: Vec<_> = found.iter().map(|item| item.close).collect();
        assert_eq!(close[..5], [true, true, true, false, true]);
    }

    // Failure case: the item after a list inside another counts from one again.
    #[test]
    fn a_list_that_starts_again_deeper_leaves_the_one_around_it() {
        let looks = [at(1, 0), at(1, 0), at(5, 2), at(5, 2), at(1, 0)];
        let looks: Vec<_> = looks.iter().map(String::as_str).collect();
        let found = found(&looks);
        let marks: Vec<_> = found.iter().map(|item| item.mark.as_str()).collect();
        assert_eq!(marks, ["1.", "2.", "i)", "ii)", "3."]);
    }

    // Failure case: the articles of a contract, numbered by their style, lose their numbers or
    // go in as list items do.
    #[test]
    fn a_style_that_numbers_itself_keeps_its_own_indent() {
        let article = "<w:pStyle w:val=\"Article\"/>";
        let clause = "<w:pStyle w:val=\"Clause\"/>";
        let own = "<w:pStyle w:val=\"Clause\"/><w:ind w:left=\"1000\" w:hanging=\"200\"/>";
        let found = found(&[article, clause, own, article]);
        let marks: Vec<_> = found
            .iter()
            .map(|item| (item.mark.as_str(), item.left, item.first))
            .collect();
        assert_eq!(
            marks,
            [
                ("Điều 1.", 0.0, 0.0),
                ("a)", 20.0, -18.0),
                ("b)", 50.0, -10.0),
                ("Điều 2.", 0.0, 0.0),
            ]
        );
    }

    #[test]
    fn numbers_are_written_as_word_writes_them() {
        let all = [
            "lowerLetter",
            "upperRoman",
            "decimalZero",
            "none",
            "chicago",
        ];
        let of = |number| all.map(|format| written(number, format));
        assert_eq!(of(4), ["d", "IV", "04", "", "4"]);
        assert_eq!(of(28), ["bb", "XXVIII", "28", "", "28"]);
        assert_eq!(written(0, "lowerLetter"), "0");
        assert_eq!(written(1994, "lowerRoman"), "mcmxciv");
    }
}
