//! A document as Word reads it.
use super::super::package::part_of;
use super::*;

fn picture(name: &str) -> Option<Given> {
    let (width, height, format) = match name {
        "wide.png" | "icon.svg" => (4_000, 1_000, ImageFormat::Png),
        "small.webp" => (40, 20, ImageFormat::WebP),
        _ => return None,
    };
    let mut out = Cursor::new(Vec::new());
    let picture = DynamicImage::new_rgb8(width, height);
    picture.write_to(&mut out, format).unwrap();
    let icon = name == "icon.svg";
    Some((out.into_inner(), icon.then_some((40, 10))))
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
    let text = "# Kế hoạch\n\nMột **đậm** và `mã <a>`,\ndòng nối.\n\n> Trích\n\n```\na\n\tb\n```\n";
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
    let mark = |level, number| format!("<w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{number}\"/>");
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
// page, one kind of picture Word cannot open, or an icon as wide as the page.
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
    let icon = format!("<wp:extent cx=\"{}\" ", 40 * PIXEL);
    has(&body("![](icon.svg)"), &[&icon]);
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
    let words =
        |text: &str| -> Vec<String> { lines(&body(text)).into_iter().map(|line| line.1).collect() };
    assert_eq!(words("> [!WARNING]\n> Cẩn thận\n"), ["Warning", "Cẩn thận"]);
    assert_eq!(
        words("<details><summary>A &amp; b</summary>\n<p>c <b>d</b></p>\n<!-- e --></details>\n"),
        ["A &amp; b", "c d"]
    );
    assert_eq!(words("H<sub>2</sub>O<br>x"), ["H2Ox"]);
}
