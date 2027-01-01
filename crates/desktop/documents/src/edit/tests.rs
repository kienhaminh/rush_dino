use std::io::Cursor;

use super::rewrite;
use crate::{DocumentKind, office, package::Package, read};

const W: &str = "xmlns:w=\"w\" xmlns:r=\"r\" xmlns:mc=\"mc\"";

fn run(look: &str, text: &str) -> String {
    format!("<w:r><w:rPr>{look}</w:rPr><w:t xml:space=\"preserve\">{text}</w:t></w:r>")
}

fn paragraph(look: &str, runs: &str) -> String {
    format!("<w:p><w:pPr>{look}</w:pPr>{runs}</w:p>")
}

fn cell(text: &str) -> String {
    format!(
        "<w:tc><w:tcPr><w:shd/></w:tcPr>{}</w:tc>",
        paragraph("", &run("", text))
    )
}

fn row(cells: &[&str]) -> String {
    let cells = cells.iter().map(|text| cell(text));
    format!("<w:tr>{}</w:tr>", cells.collect::<String>())
}

/// A letter with this body, a header twice and a first heading in its styles.
fn letter(body: &str) -> Vec<u8> {
    let link = |id: &str, kind: &str, target: &str, more: &str| {
        format!("<Relationship Id=\"{id}\" Type=\"http://x/{kind}\" Target=\"{target}\"{more}/>")
    };
    let links = [
        link(
            "r1",
            "hyperlink",
            "https://dino.vn/",
            " TargetMode=\"External\"",
        ),
        link("r2", "styles", "styles.xml", ""),
        link("r4", "header", "header1.xml", ""),
        link("r5", "header", "header2.xml", ""),
        link("r6", "image", "a.png", ""),
    ];
    let header = format!("<w:hdr {W}>{}</w:hdr>", paragraph("", &run("", "Dino")));
    let style = "<w:style w:type=\"paragraph\" w:styleId=\"H2\"><w:name w:val=\"heading 2\"/><w:pPr><w:outlineLvl w:val=\"1\"/></w:pPr></w:style>";
    office(&[
        (
            "word/document.xml",
            &format!("<w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"),
        ),
        (
            "word/_rels/document.xml.rels",
            &format!("<Relationships>{}</Relationships>", links.concat()),
        ),
        (
            "word/styles.xml",
            &format!("<w:styles {W}>{style}</w:styles>"),
        ),
        ("word/header1.xml", &header),
        ("word/header2.xml", &header),
        ("word/a.png", "not touched"),
    ])
}

fn part(file: &[u8], name: &str) -> String {
    let mut package = Package::open(Cursor::new(file)).unwrap();
    package.part(name).unwrap().unwrap()
}

/// The body after `old` became `new` in the text, without the letter's own frame.
fn changed(file: &[u8], old: &str, new: &str) -> Result<String, String> {
    let file = rewrite(DocumentKind::Docx, file, |text| {
        let (before, after) = text
            .split_once(old)
            .ok_or_else(|| format!("missing {old:?} in test document {text:?}"))?;
        Ok(format!("{before}{new}{after}"))
    })?;
    let body = part(&file, "word/document.xml");
    let body = body.split("<w:body>").nth(1).unwrap();
    Ok(body.split("<w:sectPr/>").next().unwrap().to_owned())
}

// Failure cases: a changed word takes the look of the words around it away, a sentence added
// before a link lands inside it, a word cannot be put between two others, and a tab becomes a
// letter.
#[test]
fn docx_rewrite_preserves_run_formatting_links_and_tabs() {
    let link = format!(
        "<w:hyperlink r:id=\"r1\">{}</w:hyperlink>",
        run("", "trang này")
    );
    let runs = [
        run("<w:b/>", "Giá: "),
        run("", "500 đồng, xem "),
        link.clone(),
    ]
    .concat();
    let end = "<w:r><w:tab/></w:r><w:r><w:t>cuối</w:t></w:r>";
    let all = runs + end;
    let file = letter(&paragraph("<w:jc/>", &all));
    let one = changed(&file, "500", "700 &").unwrap();
    let expected = [
        run("<w:b/>", "Giá: "),
        run("", "700 &amp; đồng, xem "),
        link,
    ]
    .concat()
        + end;
    assert_eq!(one, paragraph("<w:jc/>", &expected));
    assert!(part(&file, "word/a.png") == "not touched");
    for (old, new) in [
        ("500", "500 nghìn"),
        ("đồng", "đồng (đã có thuế)"),
        ("Giá", "Đơn Giá"),
    ] {
        let more = changed(&file, old, new).unwrap();
        assert_eq!(more, paragraph("<w:jc/>", &all.replace(old, new)), "{old}");
    }

    let two = changed(
        &file,
        "trang này](https://dino.vn/)\tcuối",
        "đây](https://dino.vn/)\tmới",
    )
    .unwrap();
    assert!(
        two.contains("đây</w:t></w:r></w:hyperlink><w:r><w:tab/></w:r><w:r><w:t"),
        "{two}"
    );
    let three = changed(&file, "\tcuối", "").unwrap();
    assert!(
        three.ends_with("</w:hyperlink><w:r></w:r><w:r></w:r></w:p>"),
        "{three}"
    );
    let refused = changed(&file, "dino.vn", "khac.vn").unwrap_err();
    assert!(refused.contains("a link"), "{refused}");
}

// Failure cases: a new line looks like nothing around it, a list or a heading is typed instead
// of made, and what goes leaves an empty line.
#[test]
fn docx_rewrite_inserts_removes_and_promotes_paragraphs() {
    let plain = paragraph("<w:ind/>", &run("<w:i/>", "Một câu thường"));
    let heading = paragraph("<w:pStyle w:val=\"H2\"/>", &run("", "Đầu"));
    let file = letter(&[heading, plain.clone(), paragraph("", &run("", "Hết"))].concat());
    let new = changed(&file, "thường\n", "thường\nThêm <một>\n## Mục\n- ý\n").unwrap();
    let added = [
        paragraph("<w:ind/>", &run("<w:i/>", "Thêm &lt;một&gt;")),
        "<w:p><w:pPr><w:pStyle w:val=\"H2\"/></w:pPr>".to_owned() + &run("", "Mục") + "</w:p>",
        paragraph("<w:ind/>", &run("<w:i/>", "• ý")),
    ];
    assert!(new.contains(&(plain.clone() + &added.concat())), "{new}");

    let gone = changed(&file, "Một câu thường\n", "").unwrap();
    assert!(
        !gone.contains("<w:ind/>") && gone.matches("<w:p>").count() == 2,
        "{gone}"
    );
    let raised = changed(&file, "Một câu", "## Một câu").unwrap();
    let raised_look = paragraph("<w:pStyle w:val=\"H2\"/>", &run("<w:i/>", "Một câu thường"));
    assert!(raised.contains(&raised_look), "{raised}");
}

// Failure cases: a row is added without the look of the others, an empty cell cannot be filled,
// a column cannot be added, or a table is left without a row.
#[test]
fn rows_and_cells_are_filled_added_and_removed() {
    let table = [
        row(&["Tên", "Giá"]),
        row(&["Bút", ""]),
        row(&["Vở|Sổ", "2"]),
    ]
    .concat();
    let table = format!("<w:tbl><w:tblPr><w:jc/></w:tblPr><w:tblGrid/>{table}</w:tbl>");
    let file = letter(&(table + &paragraph("", &run("", "Hết"))));
    let filled = changed(&file, "| Bút |  |", "| Bút | 5<br>6 |").unwrap();
    assert!(
        filled.contains("5</w:t><w:br/><w:t xml:space=\"preserve\">6"),
        "{filled}"
    );
    let added = changed(&file, "| 2 |", "| 2 |\n| Kéo\\|Dao | 9 |").unwrap();
    assert!(
        added.contains(&(row(&["Vở|Sổ", "2"]) + "<w:tr>")),
        "{added}"
    );
    assert!(
        added.contains(">Kéo|Dao</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:shd/>"),
        "{added}"
    );
    let gone = changed(&file, "| Bút |  |\n", "").unwrap();
    assert_eq!(gone.matches("<w:tr>").count(), 2);

    let old = "| Tên | Giá |\n| --- | --- |\n| Bút |  |\n| Vở\\|Sổ | 2 |\n";
    let wide = "| Tên | Giá | Số |\n| --- | --- | --- |\n| Bút | 1 | 2 |\n";
    let wide = changed(&file, old, wide).unwrap();
    assert!(
        wide.starts_with("<w:tbl><w:tblPr><w:jc/></w:tblPr>"),
        "{wide}"
    );
    assert_eq!(
        (
            wide.matches("<w:tbl>").count(),
            wide.matches("<w:tc>").count()
        ),
        (1, 6)
    );
    let none = changed(&file, old, "").unwrap();
    assert!(!none.contains("tbl"), "{none}");
    let refused = changed(&file, "| Bút |  |", "| Bút |  |\n| a | b | c |").unwrap_err();
    assert!(
        refused.contains("has 2 columns, and this row 3"),
        "{refused}"
    );
}

// Failure cases: the first page keeps the old header, and an older Word the old text of a box.
#[test]
fn docx_rewrite_updates_alternate_content_and_duplicate_headers() {
    let boxed = |text: &str| {
        format!(
            "<w:txbxContent>{}</w:txbxContent>",
            paragraph("", &run("", text))
        )
    };
    let shape = |text: &str| {
        let boxed = boxed(text);
        format!(
            "<w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing>{boxed}</w:drawing></mc:Choice><mc:Fallback><w:pict>{boxed}</w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"
        )
    };
    let file = letter(&shape("Trong khung"));
    assert_eq!(
        changed(&file, "Trong", "Ngoài").unwrap(),
        shape("Ngoài khung")
    );
    let file = rewrite(DocumentKind::Docx, &file, |text| {
        Ok(text.replace("Dino", "Rex"))
    })
    .unwrap();
    for name in ["word/header1.xml", "word/header2.xml"] {
        assert!(part(&file, name).contains(">Rex<"), "{name}");
    }
}

// Failure cases: half a table of contents goes and the file does not open, a bookmark ends
// without a start, and a signed file is no longer whole.
#[test]
fn a_change_that_would_break_the_file_is_refused() {
    let field = |kind: &str| format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>");
    let contents = paragraph("", &(field("begin") + &run("", "Mục lục")));
    let mark = "<w:bookmarkStart w:id=\"1\" w:name=\"a\"/>";
    let marked = paragraph("", &(mark.to_owned() + &run("", "Có dấu")));
    let ends = "<w:bookmarkEnd w:id=\"1\"/>";
    let last = paragraph("", &(run("", "Cuối") + &field("end") + ends));
    let file = letter(&[contents, marked, last].concat());
    let refused = changed(&file, "Mục lục\n", "").unwrap_err();
    assert!(refused.contains("table of contents"), "{refused}");
    let gone = changed(&file, "Có dấu\n", "").unwrap();
    assert!(gone.contains(&format!("</w:p>{mark}<w:p>")), "{gone}");

    let body = format!(
        "<w:document {W}><w:body>{}</w:body></w:document>",
        paragraph("", &run("", "a"))
    );
    let signed = office(&[
        ("word/document.xml", &body),
        ("_xmlsignatures/sig1.xml", "<a/>"),
    ]);
    let refused = rewrite(DocumentKind::Docx, &signed, |_| Ok("b".into())).unwrap_err();
    assert!(refused.contains("signed"), "{refused}");
}

// Failure cases: a line of a slide loses its level, the notes cannot be changed, a line on a
// slide without any text has nowhere to go, or the name of a slide is taken for its text.
#[test]
fn a_slide_is_changed_line_by_line() {
    const P: &str = "xmlns:p=\"p\" xmlns:a=\"a\" xmlns:r=\"r\"";
    let line = |look: &str, text: &str| {
        format!("<a:p>{look}<a:r><a:rPr b=\"1\"/><a:t>{text}</a:t></a:r></a:p>")
    };
    let shape = |kind: &str, body: &str| {
        format!("<p:sp><p:nvPr><p:ph type=\"{kind}\"/></p:nvPr><p:txBody>{body}</p:txBody></p:sp>")
    };
    let slide =
        |shapes: &str| format!("<p:sld {P}><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>");
    let points = line("", "Ý chính") + &line("<a:pPr lvl=\"1\"/>", "Ý phụ");
    let notes = format!(
        "<p:notes {P}>{}</p:notes>",
        shape("body", &line("", "Nói chậm"))
    );
    let file = office(&[
        ("ppt/slides/slide1.xml", &slide(&shape("body", &points))),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            "<Relationships><Relationship Id=\"r1\" Type=\"http://x/notesSlide\" Target=\"../notesSlides/notesSlide1.xml\"/></Relationships>",
        ),
        ("ppt/notesSlides/notesSlide1.xml", &notes),
        (
            "ppt/slides/slide2.xml",
            &slide(&shape("title", "<a:p><a:endParaRPr lang=\"vi\"/></a:p>")),
        ),
    ]);
    let change = |old: &str, new: &str| {
        rewrite(DocumentKind::Pptx, &file, |text| {
            assert!(text.contains(old), "{text}");
            Ok(text.replacen(old, new, 1))
        })
    };
    let more = change("- Ý phụ\n", "- Ý phụ\n- Thêm\n").unwrap();
    let expected = points.clone() + &line("<a:pPr lvl=\"1\"/>", "Thêm");
    assert_eq!(
        part(&more, "ppt/slides/slide1.xml"),
        slide(&shape("body", &expected))
    );
    let notes = change("Nói chậm", "Nói nhanh\nvà to").unwrap();
    let notes = part(&notes, "ppt/notesSlides/notesSlide1.xml");
    assert!(
        notes.contains(&(line("", "Nói nhanh") + &line("", "và to"))),
        "{notes}"
    );
    let filled = change("--- Slide 2 of 2 ---", "--- Slide 2 of 2 ---\nCảm ơn").unwrap();
    let filled = part(&filled, "ppt/slides/slide2.xml");
    assert!(
        filled.contains("<a:rPr lang=\"vi\"/><a:t>Cảm ơn</a:t>"),
        "{filled}"
    );
    let refused = change("Slide 2 of 2", "Slide 3 of 3").unwrap_err();
    assert!(refused.contains("cannot be changed as text"), "{refused}");
}

#[test]
fn docx_rewrite_adds_first_paragraph_to_empty_body_and_rejects_noop() {
    let file = letter("");
    let new = changed(&file, "[Header] Dino", "[Header] Dino\n\nXin chào").unwrap();
    assert_eq!(
        new,
        "<w:p><w:r><w:t xml:space=\"preserve\">Xin chào</w:t></w:r></w:p>"
    );
    let same = rewrite(DocumentKind::Docx, &file, |text| Ok(text.to_owned()));
    assert!(same.is_err());
    assert!(read(Cursor::new(&file), None, 100).unwrap().is_ok());
}
