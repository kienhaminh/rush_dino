use std::io::Read as _;

use zip::ZipArchive;

use super::*;
use crate::workbook::results::Given;

/// Two sheets. The second reads the first, whose column C is one formula filled down.
fn costs() -> Vec<(&'static str, String)> {
    let parts = [
        (
            "[Content_Types].xml",
            "<Types><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/calcChain.xml\" ContentType=\"c\"/></Types>",
        ),
        (
            "xl/workbook.xml",
            "<workbook xmlns=\"main\" xmlns:r=\"r\"><sheets><sheet name=\"Chi\" sheetId=\"1\" r:id=\"r1\"/><sheet name=\"Tổng kết\" sheetId=\"5\" r:id=\"r2\"/></sheets><definedNames><definedName name=\"tien\">Chi!$C$2:$C$4</definedName></definedNames></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"r1\" Type=\"http://x/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"r2\" Type=\"http://x/worksheet\" Target=\"worksheets/sheet2.xml\"/><Relationship Id=\"r3\" Type=\"http://x/styles\" Target=\"styles.xml\"/><Relationship Id=\"r4\" Type=\"http://x/calcChain\" Target=\"calcChain.xml\"/></Relationships>",
        ),
        ("xl/calcChain.xml", "<calcChain/>"),
        (
            "xl/styles.xml",
            "<styleSheet><cellXfs count=\"3\"><xf numFmtId=\"0\"/><xf numFmtId=\"3\" fontId=\"1\" applyNumberFormat=\"1\"><alignment/></xf><xf numFmtId=\"49\"/></cellXfs></styleSheet>",
        ),
        (
            "xl/worksheets/sheet1.xml",
            "<worksheet xmlns=\"main\"><dimension ref=\"A1:C5\"/><cols><col min=\"2\" max=\"3\" width=\"14\"/></cols><sheetData>\
            <row r=\"1\" spans=\"1:3\"><c r=\"A1\" t=\"inlineStr\"><is><t>Tên</t></is></c></row>\
            <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>Bàn</t></is></c><c r=\"B2\" s=\"1\"><v>2</v></c><c r=\"C2\" s=\"1\"><f t=\"shared\" ref=\"C2:C4\" si=\"0\">B2*10</f><v>20</v></c></row>\
            <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>Ghế</t></is></c><c r=\"B3\" s=\"1\"><v>3</v></c><c r=\"C3\" s=\"1\"><f t=\"shared\" si=\"0\"/><v>30</v></c></row>\
            <row r=\"4\"><c r=\"A4\" t=\"inlineStr\"><is><t>Tủ</t></is></c><c r=\"B4\" s=\"1\"><v>4</v></c><c r=\"C4\" s=\"1\"><f t=\"shared\" si=\"0\"/><v>40</v></c></row>\
            <row r=\"6\"><c r=\"C6\" s=\"1\"><f>SUM(C2:C4)</f><v>90</v></c></row>\
            </sheetData><mergeCells count=\"2\"><mergeCell ref=\"A6:B6\"/><mergeCell ref=\"A3:A4\"/></mergeCells>\
            <conditionalFormatting sqref=\"C2:C4\"><cfRule type=\"expression\"><formula>$C2&gt;25</formula></cfRule></conditionalFormatting></worksheet>",
        ),
        (
            "xl/worksheets/sheet2.xml",
            "<worksheet xmlns=\"main\"><sheetData><row r=\"1\"><c r=\"A1\"><f>Chi!C6*2</f><v>180</v></c><c r=\"B1\"><f>Chi!C3</f><v>30</v></c></row></sheetData></worksheet>",
        ),
    ];
    parts.map(|(name, text)| (name, text.to_owned())).into()
}

/// Works out `=A`, sums of an area, and products, which is all these tests need.
fn count(csv: &str) -> Option<HashMap<(u32, u32), Given>> {
    let rows: Vec<Vec<String>> = csv
        .lines()
        .map(|line| {
            let cells = line
                .split(',')
                .map(|cell| cell.trim_matches('"').replace("\"\"", "\""));
            cells
                .map(|cell| cell.trim_start_matches('=').to_owned())
                .collect()
        })
        .collect();
    fn cell(rows: &[Vec<String>], row: u32, column: u32) -> Option<f64> {
        let text = rows.get(row as usize - 1)?.get(column as usize - 1)?;
        text.split('*')
            .map(|part| {
                let inside = part
                    .strip_prefix("SUM(")
                    .and_then(|part| part.strip_suffix(')'));
                if let Some(area) = inside.map_or_else(|| tables::area(part), tables::area) {
                    let cells = (area.rows.0..=area.rows.1).flat_map(|row| {
                        (area.columns.0..=area.columns.1).map(move |column| (row, column))
                    });
                    return Some(
                        cells
                            .filter_map(|(row, column)| cell(rows, row, column))
                            .sum(),
                    );
                }
                part.parse::<f64>().ok()
            })
            .product()
    }
    let mut found = HashMap::new();
    for (row, cells) in (1..).zip(&rows) {
        for (column, text) in (1..).zip(cells) {
            let given = match cell(&rows, row, column) {
                Some(number) => Given::Number(number),
                None if text == "NOT_KNOWN" => Given::Fault("#NAME?".into()),
                None => continue,
            };
            found.insert((row, column), given);
        }
    }
    Some(found)
}

struct File(Vec<u8>, Vec<String>);

impl File {
    fn part(&self, name: &str) -> String {
        let mut archive = ZipArchive::new(Cursor::new(&self.0)).unwrap();
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    /// The cell as the sheet's part has it.
    fn cell(&self, sheet: u32, name: &str) -> String {
        let text = self.part(&format!("xl/worksheets/sheet{sheet}.xml"));
        let start = text.find(&format!("<c r=\"{name}\"")).unwrap();
        let end = text[start..].find("><").map(|_| {
            let rest = &text[start..];
            let empty = rest.find("/>").filter(|end| !rest[..*end].contains('>'));
            empty.map_or_else(|| rest.find("</c>").unwrap() + 4, |end| end + 2)
        });
        text[start..start + end.unwrap()].to_owned()
    }

    fn has(&self, part: &str, texts: &[&str]) {
        let whole = self.part(part);
        for text in texts {
            assert!(whole.contains(text), "{text} is not in {whole}");
        }
    }
}

fn change(parts: &[(&str, String)], changes: &[(&str, &str)]) -> Result<File, String> {
    let own = |text: &&str| (*text).to_owned();
    let changes: Vec<_> = changes
        .iter()
        .map(|(at, says)| (own(at), own(says)))
        .collect();
    let parts: Vec<_> = parts
        .iter()
        .map(|(name, xml)| (*name, xml.as_str()))
        .collect();
    set_cells(&crate::office(&parts), &changes, &count)
        .map(|changed| File(changed.file, changed.notes))
}

fn why(parts: &[(&str, String)], at: &str, says: &str) -> String {
    match change(parts, &[(at, says)]) {
        Ok(_) => panic!("{at} took {says}"),
        Err(why) => why,
    }
}

// Failure cases: a sum keeps its old result, a formula on another sheet too, a number is written
// as a text, the file asks for no recalculation, and Excel finds a chain that names gone cells.
#[test]
fn a_new_value_reaches_every_formula_that_reads_it() {
    let file = change(&costs(), &[("Chi!B3", "5")]).unwrap();
    assert_eq!(file.cell(1, "B3"), "<c r=\"B3\" s=\"1\"><v>5</v></c>");
    let shared = "<c r=\"C3\" s=\"1\"><f t=\"shared\" si=\"0\"/><v>50</v></c>";
    assert_eq!(file.cell(1, "C3"), shared);
    assert_eq!(
        file.cell(1, "C6"),
        "<c r=\"C6\" s=\"1\"><f>SUM(C2:C4)</f><v>110</v></c>"
    );
    assert_eq!(
        file.cell(2, "A1"),
        "<c r=\"A1\"><f>Chi!C6*2</f><v>220</v></c>"
    );
    file.has(
        "xl/workbook.xml",
        &["</definedNames><calcPr fullCalcOnLoad=\"1\"/>"],
    );
    assert!(!file.part("[Content_Types].xml").contains("calcChain"));
    assert!(
        !file
            .part("xl/_rels/workbook.xml.rels")
            .contains("calcChain")
    );
    assert_eq!(file.1, Vec::<String>::new());
}

// Failure cases: the cells a formula was filled into lose it with the first, one no program here
// can work out keeps an old result, and what reads it too.
#[test]
fn set_cells_breaks_shared_formula_and_notes_uncomputed_dependents() {
    let file = change(&costs(), &[("Chi!C2", "=B2*20"), ("Chi!B4", "")]).unwrap();
    assert_eq!(
        file.cell(1, "C2"),
        "<c r=\"C2\" s=\"1\"><f>B2*20</f><v>40</v></c>"
    );
    assert_eq!(
        file.cell(1, "C3"),
        "<c r=\"C3\" s=\"1\"><f>B3*10</f><v>30</v></c>"
    );
    assert_eq!(file.cell(1, "B4"), "<c r=\"B4\" s=\"1\"/>");
    let file = change(&costs(), &[("Chi!C2", "=OFFSET(B2;0;0)")]).unwrap();
    assert_eq!(
        file.cell(1, "C2"),
        "<c r=\"C2\" s=\"1\"><f>OFFSET(B2,0,0)</f></c>"
    );
    assert_eq!(file.cell(2, "A1"), "<c r=\"A1\"><f>Chi!C6*2</f></c>");
    let note = "Without a result until Excel opens the file: Chi!C2, Chi!C6, Tổng kết!A1";
    assert_eq!(file.1, [note]);
}

// Failure cases: 0912… loses its nought, a date becomes a text, a new row does not look like the
// others, `_x000D_` turns into the end of a line, and a formula over an area moves nowhere.
#[test]
fn set_cells_parses_strings_numbers_dates_percentages_booleans_and_ranges() {
    let typed = [
        ("Chi!A5", "Kệ & <giá> _x000D_"),
        ("Chi!B5", "1500000"),
        ("Chi!C5:C5", "=B5*10"),
        ("Chi!D2", "2026-12-24"),
        ("Chi!D3", "12.5%"),
        ("Chi!D4", "0912345678"),
        ("Chi!D5", "'=5"),
        ("Chi!E2:E3", "=$B$2*B2"),
        ("Chi!E4", "TRUE"),
        ("Chi!A7", "4.5"),
    ];
    let file = change(&costs(), &typed).unwrap();
    let text = |name: &str, says: &str| {
        let is = format!("<is><t xml:space=\"preserve\">{says}</t></is>");
        assert_eq!(
            file.cell(1, name),
            format!("<c r=\"{name}\" t=\"inlineStr\">{is}</c>")
        );
    };
    text("A5", "Kệ &amp; &lt;giá&gt; _x005F_x000D_");
    text("D4", "0912345678");
    text("D5", "=5");
    assert_eq!(file.cell(1, "B5"), "<c r=\"B5\" s=\"1\"><v>1500000</v></c>");
    assert_eq!(
        file.cell(1, "C5"),
        "<c r=\"C5\" s=\"1\"><f>B5*10</f><v>15000000</v></c>"
    );
    assert_eq!(file.cell(1, "D2"), "<c r=\"D2\" s=\"3\"><v>46380</v></c>");
    assert_eq!(file.cell(1, "D3"), "<c r=\"D3\" s=\"4\"><v>0.125</v></c>");
    assert!(file.cell(1, "E3").contains("<f>$B$2*B3</f>"));
    assert_eq!(file.cell(1, "E4"), "<c r=\"E4\" t=\"b\"><v>1</v></c>");
    file.has(
        "xl/worksheets/sheet1.xml",
        &["<dimension ref=\"A1:E7\"/>", "<row r=\"5\">"],
    );
    let rows = file.part("xl/worksheets/sheet1.xml");
    let at = |row: u32| rows.find(&format!("<row r=\"{row}\"")).unwrap();
    assert!(at(4) < at(5) && at(5) < at(6) && at(6) < at(7));
    file.has(
        "xl/styles.xml",
        &[
            "<cellXfs count=\"5\">",
            "<xf numFmtId=\"14\" applyNumberFormat=\"1\" />",
        ],
    );
}

#[test]
fn a_sheet_that_is_not_there_is_added_and_can_be_read() {
    let changes = [
        ("Ghi chú!A1", "3"),
        ("'Ghi chú'!A2", "=A1*Chi!C6"),
        ("tổng kết!C1", "='Ghi chú'!A2"),
    ];
    let file = change(&costs(), &changes).unwrap();
    assert_eq!(
        file.cell(3, "A2"),
        "<c r=\"A2\"><f>A1*Chi!C6</f><v>270</v></c>"
    );
    assert_eq!(
        file.cell(2, "C1"),
        "<c r=\"C1\"><f>'Ghi chú'!A2</f><v>270</v></c>"
    );
    file.has(
        "xl/workbook.xml",
        &["<sheet name=\"Ghi chú\" sheetId=\"6\""],
    );
    file.has(
        "[Content_Types].xml",
        &["PartName=\"/xl/worksheets/sheet3.xml\""],
    );
    assert_eq!(file.1, ["There was no sheet \"Ghi chú\", so it was added"]);
}

#[test]
fn set_cells_rejects_invalid_targets_formulas_merges_and_duplicates() {
    let costs = costs();
    assert!(why(&costs, "B2", "1").contains("Chi!B2, Tổng kết!B2"));
    assert!(why(&costs, "Chi!A4", "x").contains("write to A3 instead"));
    assert!(why(&costs, "Chi!B2", "=SUM(B3").contains("bracket"));
    assert!(why(&costs, "Chi!B2", "=Khác!A1").contains("no sheet \"Khác\""));
    assert!(why(&costs, "Chi!B2", "=Hang[Giá]").contains("no tables"));
    assert!(why(&costs, "Chi!hai", "1").contains("names no cells"));
    assert!(why(&costs, "a/b!A1", "1").contains("cannot be called that"));
    assert!(why(&costs, "Chi!5:5", "x").contains("\"insert\" or \"delete\""));
    let twice = [("Chi!B2:B4", "1"), ("Chi!B3", "2")];
    assert!(change(&costs, &twice).is_err_and(|why| why.contains("given twice")));
}

// Failure cases: a sum loses its last row, a formula on another sheet reads the wrong cell, a
// color stays where the rows were, and new rows do not look like the ones above.
#[test]
fn row_and_column_insert_delete_shifts_formulas_merges_and_named_ranges() {
    let changes = [("Chi!4:5", "insert"), ("Chi!B4", "1"), ("Chi!C4", "=B4*10")];
    let file = change(&costs(), &changes).unwrap();
    assert_eq!(
        file.cell(1, "C4"),
        "<c r=\"C4\" s=\"1\"><f>B4*10</f><v>10</v></c>"
    );
    assert_eq!(file.cell(1, "C5"), "<c r=\"C5\" s=\"1\"/>");
    assert_eq!(
        file.cell(1, "C6"),
        "<c r=\"C6\" s=\"1\"><f>B6*10</f><v>40</v></c>"
    );
    assert_eq!(
        file.cell(1, "C8"),
        "<c r=\"C8\" s=\"1\"><f>SUM(C2:C6)</f><v>100</v></c>"
    );
    assert_eq!(
        file.cell(2, "A1"),
        "<c r=\"A1\"><f>Chi!C8*2</f><v>200</v></c>"
    );
    let moved = [
        "ref=\"A8:B8\"",
        "ref=\"A3:A6\"",
        "sqref=\"C2:C6\"",
        "<formula>$C2&gt;25",
    ];
    file.has("xl/worksheets/sheet1.xml", &moved);
    file.has("xl/workbook.xml", &["Chi!$C$2:$C$6"]);

    let file = change(&costs(), &[("Chi!3:4", "delete"), ("Chi!A:A", "insert")]).unwrap();
    assert_eq!(
        file.cell(1, "D4"),
        "<c r=\"D4\" s=\"1\"><f>SUM(D2:D2)</f><v>20</v></c>"
    );
    assert_eq!(
        file.cell(2, "A1"),
        "<c r=\"A1\"><f>Chi!D4*2</f><v>40</v></c>"
    );
    assert!(
        file.cell(2, "B1")
            .starts_with("<c r=\"B1\"><f>Chi!#REF!</f>")
    );
    let moved = [
        "<mergeCells count=\"1\"><mergeCell ref=\"B4:C4\"/></mergeCells>",
        "<col min=\"3\" max=\"4\"",
    ];
    file.has("xl/worksheets/sheet1.xml", &moved);
}

/// `costs` with a table on the first sheet, and pictures and comments beside it.
fn table() -> Vec<(&'static str, String)> {
    let mut parts = costs();
    let sheet = &mut parts[5].1;
    *sheet = sheet.replace("<mergeCell ref=\"A3:A4\"/>", "");
    *sheet = sheet.replace("</row><row r=\"2\">", "<c r=\"B1\" t=\"inlineStr\"><is><t>SL</t></is></c><c r=\"C1\" t=\"inlineStr\"><is><t>Tiền</t></is></c></row><row r=\"2\">");
    *sheet = sheet.replace("SUM(C2:C4)", "SUM(Hang[Tiền])");
    parts.extend([
        ("xl/worksheets/_rels/sheet1.xml.rels", "<Relationships><Relationship Id=\"r1\" Type=\"http://x/table\" Target=\"../tables/table1.xml\"/><Relationship Id=\"r2\" Type=\"http://x/drawing\" Target=\"../drawings/drawing1.xml\"/><Relationship Id=\"r3\" Type=\"http://x/comments\" Target=\"../comments1.xml\"/></Relationships>".to_owned()),
        ("xl/tables/table1.xml", "<table xmlns=\"main\" name=\"Hang\" displayName=\"Hang\" ref=\"A1:C4\"><autoFilter ref=\"A1:C4\"/><tableColumns count=\"3\"><tableColumn id=\"1\" name=\"Tên\"/><tableColumn id=\"2\" name=\"SL\"/><tableColumn id=\"3\" name=\"Tiền\"><calculatedColumnFormula>Hang[[#This Row],[SL]]*10</calculatedColumnFormula></tableColumn></tableColumns></table>".to_owned()),
        ("xl/drawings/drawing1.xml", "<d><twoCellAnchor><from><col>4</col><row>3</row></from><to><col>8</col><row>9</row></to></twoCellAnchor></d>".to_owned()),
        ("xl/comments1.xml", "<comments><commentList><comment ref=\"B2\"/><comment ref=\"B4\"/></commentList></comments>".to_owned()),
        ("xl/charts/chart1.xml", "<c><f>Chi!$C$2:$C$4</f></c>".to_owned()),
    ]);
    parts
}

// Failure cases: Excel mends a file whose table and cells call a column by two names, a new row
// is left out of the table, or stays without the formula of its column.
#[test]
fn a_table_keeps_its_names_and_grows_with_its_rows() {
    let changes = [
        ("Chi!B1", "Số lượng"),
        ("Chi!A5", "Kệ"),
        ("Chi!B5", "6"),
        ("Chi!E1", "=SUM(Hang[Số lượng])"),
    ];
    let file = change(&table(), &changes).unwrap();
    let renamed = [
        "ref=\"A1:C5\"><autoFilter ref=\"A1:C5\"",
        "name=\"Số lượng\"",
        "Hang[[#This Row],[Số lượng]]*10",
    ];
    file.has("xl/tables/table1.xml", &renamed);
    assert_eq!(
        file.cell(1, "C5"),
        "<c r=\"C5\" s=\"1\"><f>B5*10</f><v>60</v></c>"
    );
    assert_eq!(
        file.cell(1, "C6"),
        "<c r=\"C6\" s=\"1\"><f>SUM(Hang[Tiền])</f><v>150</v></c>"
    );
    assert_eq!(
        file.cell(1, "E1"),
        "<c r=\"E1\"><f>SUM(Hang[Số lượng])</f><v>15</v></c>"
    );
    assert_eq!(
        file.1,
        ["Chi!C5 took the formula of the rest of the column"]
    );
    assert!(why(&table(), "Chi!B1", "tên").contains("have one name"));
    assert!(why(&table(), "Chi!B:B", "delete").contains("The table Hang fills A1:C4"));
    assert!(why(&table(), "Chi!1:1", "delete").contains("needs its row of names"));
}

#[test]
fn tables_pictures_comments_and_charts_move_along() {
    let changes = [
        ("Chi!2:2", "delete"),
        ("Chi!4:4", "insert"),
        ("Chi!A:A", "insert"),
    ];
    let file = change(&table(), &changes).unwrap();
    file.has(
        "xl/tables/table1.xml",
        &["ref=\"B1:D4\"><autoFilter ref=\"B1:D4\""],
    );
    file.has(
        "xl/drawings/drawing1.xml",
        &["<from><col>5</col><row>3</row></from><to><col>9</col><row>9</row></to>"],
    );
    file.has(
        "xl/comments1.xml",
        &["<commentList><comment ref=\"C4\"/></commentList>"],
    );
    file.has("xl/charts/chart1.xml", &["<f>Chi!$D$2:$D$4</f>"]);
}
