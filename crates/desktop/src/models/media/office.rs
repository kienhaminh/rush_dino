//! Word, Excel, PowerPoint and plain formatted files as pages of HTML. macOS's own converters
//! write them; what they leave out is read from the file here and mended in the page by
//! `web_page/office.js`.

use std::{
    fs::File,
    io::{Read as _, Seek as _, SeekFrom, Write as _},
    path::Path,
};

use roxmltree::{Document, Node};
use rushdino_documents::word::{line_of, lists};
use serde::Serialize;
use zip::ZipArchive;

mod words;

/// Where a zip's closing record is looked for: it is 22 bytes, then a comment of up to 64 KiB.
const ZIP_END: u64 = 22 + 65_535;
/// The most read of one part of a file, however large it unpacks.
const MAX_PART: u64 = 64 * 1024 * 1024;
/// The page the converters write.
pub const PAGE: &str = "Preview.html";

/// How the page lays the file out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Paper, one long sheet.
    Letter,
    /// Slides under each other.
    Deck,
    /// Sheets of cells, one shown at a time.
    Workbook,
}

/// A file as pages, with the folder their pictures are in.
#[derive(Debug)]
pub struct Office {
    pub kind: Kind,
    /// The one page, or a workbook's sheets.
    pub parts: Vec<Part>,
    /// What the pages do not show as the file has it.
    pub lacks: Vec<&'static str>,
    pub bytes: u64,
    note: Note,
    folder: std::path::PathBuf,
    _made_in: tempfile::TempDir,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    text: String,
}

/// What `office.js` mends the page with.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
struct Note {
    /// The font and size of text that names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<f32>,
    /// The room under a paragraph that names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<f32>,
    /// What each table takes from its style. The converter knows only what a table, a cell or a
    /// paragraph names itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tables: Vec<Table>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    items: Vec<lists::Item>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
struct Table {
    lined: bool,
    /// The room under its paragraphs, in place of the document's.
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<f32>,
}

impl Office {
    /// The folder the page's own files are read from.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Page `part` with the app's note in front, on `ground` (a CSS color) at `zoom`.
    pub fn page(&self, part: usize, ground: &str, zoom: f32) -> String {
        #[derive(Serialize)]
        struct Whole<'a> {
            kind: Kind,
            zoom: f32,
            #[serde(flatten)]
            note: &'a Note,
        }
        let note = Whole {
            kind: self.kind,
            zoom,
            note: &self.note,
        };
        let note = serde_json::to_string(&note)
            .unwrap_or_default()
            .replace('&', "&amp;")
            .replace('"', "&quot;");
        let text = self.parts.get(part).map_or("", |part| part.text.as_str());
        // No doctype: the converters count on lengths without a unit.
        format!(
            "<meta name=\"rushdino\" content=\"{note}\">\
             <style>html{{visibility:hidden;background:{ground}}}</style>{text}"
        )
    }
}

impl Office {
    /// What the pages say, for a bot that reads the file.
    pub fn text(&self) -> String {
        let count = self.parts.len();
        let parts = self.parts.iter().enumerate().map(|(at, part)| {
            let words = words::of(&part.text);
            match part.name.as_str() {
                "" => words,
                name => format!("--- Sheet \"{name}\" ({} of {count}) ---\n{words}", at + 1),
            }
        });
        parts.collect::<Vec<_>>().join("\n\n")
    }
}

/// Turns the file into pages. Call away from the main thread: the converters are programs.
pub fn read(file: &Path, bytes: u64) -> Result<Office, String> {
    if !cfg!(target_os = "macos") {
        return Err("Office files show here in the macOS app.".into());
    }
    let unread = |error: std::io::Error| format!("This file can't be read: {error}");
    if !is_whole(file, bytes).map_err(unread)? {
        return Err("This file is damaged, or still being written.".into());
    }
    let made_in = tempfile::tempdir().map_err(unread)?;
    let extension = extension(file);
    let quick = match extension.as_str() {
        "rtf" | "odt" => false,
        _ => quick_look(file, made_in.path()),
    };
    let made = quick
        || match extension.as_str() {
            "pptx" => {
                let mended = made_in.path().join("mended.pptx");
                matches!(with_notes_named(file, &mended), Ok(true))
                    && quick_look(&mended, made_in.path())
            }
            "rtf" | "odt" | "doc" | "docx" => textutil(file, made_in.path()),
            _ => false,
        };
    if !made {
        return Err("macOS can't read this file. It may be locked with a password.".into());
    }
    gather(file, bytes, made_in)
}

fn extension(file: &Path) -> String {
    file.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// First page or cover slide of a private, staged copy. Quick Look's workbook
/// thumbnail shows only the leftmost cells, so spreadsheets use the table view.
pub(crate) fn cover(file: &Path) -> Option<image::RgbaImage> {
    let out = tempfile::tempdir().ok()?;
    let mut command = std::process::Command::new("/usr/bin/qlmanage");
    command
        .args(["-t", "-s", "1280", "-o"])
        .arg(out.path())
        .arg(file);
    if !ran(command) {
        return None;
    }
    let mut name = file.file_name()?.to_os_string();
    name.push(".png");
    Some(image::open(out.path().join(name)).ok()?.into_rgba8())
}

/// Quick Look's page of the file, in `into`. Its exit code says nothing; the page does.
fn quick_look(file: &Path, into: &Path) -> bool {
    let mut command = std::process::Command::new("/usr/bin/qlmanage");
    command.args(["-p", "-o"]).arg(into).arg(file);
    ran(command) && page_in(into).is_some()
}

/// The page of a formatted text file, by the converter behind TextEdit.
fn textutil(file: &Path, into: &Path) -> bool {
    let mut command = std::process::Command::new("/usr/bin/textutil");
    command
        .args(["-convert", "html", "-output"])
        .arg(into.join(PAGE))
        .arg(file);
    ran(command) && page_in(into).is_some()
}

/// Runs a converter to its end, which it is given a minute for.
fn ran(mut command: std::process::Command) -> bool {
    use std::process::Stdio;
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// The folder in `made_in` that holds the page: itself, or the one Quick Look makes.
fn page_in(made_in: &Path) -> Option<std::path::PathBuf> {
    if made_in.join(PAGE).is_file() {
        return Some(made_in.to_owned());
    }
    std::fs::read_dir(made_in)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|folder| folder.join(PAGE).is_file())
}

/// The pages the converters wrote, with what the file says about them.
fn gather(file: &Path, bytes: u64, made_in: tempfile::TempDir) -> Result<Office, String> {
    let unread = |error: std::io::Error| format!("This file can't be read: {error}");
    let folder = page_in(made_in.path())
        .ok_or("macOS can't read this file.")?
        .canonicalize()
        .map_err(unread)?;
    let text_of = |name: &str| {
        std::fs::read(folder.join(name))
            // A page break of Word's comes as a letter that shows as a box.
            .map(|text| String::from_utf8_lossy(&text).replace('\u{c}', ""))
            .map(|text| with_styles(&text, &folder))
    };
    let text = text_of(PAGE).map_err(unread)?;
    let kind = match extension(file).as_str() {
        "ppt" | "pptx" => Kind::Deck,
        "xls" | "xlsx" => Kind::Workbook,
        _ => Kind::Letter,
    };
    let mut parts = Vec::new();
    for (name, page) in sheets(&text) {
        parts.push(Part {
            name,
            text: text_of(&page).map_err(unread)?,
        });
    }
    if parts.is_empty() {
        parts.push(Part {
            name: String::new(),
            text,
        });
    }
    let archive = File::open(file)
        .ok()
        .and_then(|file| ZipArchive::new(file).ok());
    let (note, lacks) = match (kind, archive) {
        (Kind::Letter, Some(mut archive)) => (letter_note(&mut archive), Vec::new()),
        (Kind::Workbook, Some(mut archive)) => (Note::default(), workbook_lacks(&mut archive)),
        _ => Default::default(),
    };
    let lacks = match extension(file).as_str() {
        "xls" if std::fs::read(file).is_ok_and(|book| has_old_chart(&book)) => vec![CHARTS],
        "rtf" | "odt" => plain_lacks(file),
        _ => lacks,
    };
    Ok(Office {
        kind,
        parts,
        lacks,
        bytes,
        note,
        folder,
        _made_in: made_in,
    })
}

/// A workbook's sheets, by name and page, from the tabs Quick Look puts under them.
fn sheets(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some((_, tab)) = rest.split_once("<div class=\"TabHeader\">") {
        let Some((name, after)) = tab.split_once("</div>") else {
            break;
        };
        let page = after
            .strip_prefix("<a href=\"")
            .and_then(|after| after.split_once('"'))
            .map(|(page, _)| page)
            .filter(|page| is_beside(page));
        if let Some(page) = page {
            let name = name
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&");
            found.push((name, page.to_owned()));
        }
        rest = after;
    }
    found
}

/// The page with the style sheets beside it written into it: the page is mended before a file it
/// links to is there.
fn with_styles(text: &str, folder: &Path) -> String {
    const LINK: &str = "<link href=\"";
    let mut whole = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, link)) = rest.split_once(LINK) {
        whole.push_str(before);
        let styles = link.split_once('>').and_then(|(link, after)| {
            let name = link.split('"').next().filter(|name| is_beside(name))?;
            let styles = std::fs::read_to_string(folder.join(name)).ok()?;
            (name.ends_with(".css") && !styles.contains("</")).then_some((styles, after))
        });
        rest = if let Some((styles, after)) = styles {
            whole.push_str(&format!("<style>{styles}</style>"));
            after
        } else {
            whole.push_str(LINK);
            link
        };
    }
    whole + rest
}

/// Whether the converter wrote this file beside its page: never a path to another.
fn is_beside(name: &str) -> bool {
    name.starts_with("Attachment") && !name.contains(['/', '\\'])
}

/// The newer formats are zips, whose last record is written last. The rest are taken as they are.
fn is_whole(file: &Path, bytes: u64) -> std::io::Result<bool> {
    let mut file = File::open(file)?;
    let mut start = [0; 4];
    if bytes < 4 {
        return Ok(false);
    }
    file.read_exact(&mut start)?;
    if start != *b"PK\x03\x04" {
        return Ok(true);
    }
    file.seek(SeekFrom::Start(bytes.saturating_sub(ZIP_END)))?;
    let mut end = Vec::new();
    file.take(ZIP_END).read_to_end(&mut end)?;
    Ok(end.windows(4).any(|record| record == b"PK\x05\x06"))
}

fn part_of(archive: &mut ZipArchive<File>, name: &str) -> Option<String> {
    let mut text = String::new();
    let part = archive.by_name(name).ok()?;
    part.take(MAX_PART).read_to_string(&mut text).ok()?;
    Some(text)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.tag_name().name() == name)
}

/// An attribute by its name, whatever namespace it is in.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

/// What a letter's text and tables look like where the converter does not say.
fn letter_note(archive: &mut ZipArchive<File>) -> Note {
    let Some(styles) = part_of(archive, "word/styles.xml") else {
        return Note::default();
    };
    let Ok(styles) = Document::parse(&styles) else {
        return Note::default();
    };
    let run = child(styles.root_element(), "docDefaults")
        .and_then(|defaults| child(defaults, "rPrDefault"))
        .and_then(|defaults| child(defaults, "rPr"));
    let fonts = run.and_then(|run| child(run, "rFonts"));
    let font = fonts
        .and_then(|fonts| value(fonts, "ascii"))
        .map(str::to_owned)
        .or_else(|| {
            let of_theme = fonts.and_then(|fonts| value(fonts, "asciiTheme"))?;
            let theme = part_of(archive, "word/theme/theme1.xml")?;
            let theme = Document::parse(&theme).ok()?;
            let group = if of_theme.starts_with("major") {
                "majorFont"
            } else {
                "minorFont"
            };
            let group = theme
                .descendants()
                .find(|node| node.tag_name().name() == group)?;
            value(child(group, "latin")?, "typeface").map(str::to_owned)
        })
        .filter(|font| !font.is_empty());
    let size = run
        .and_then(|run| child(run, "sz"))
        .and_then(|size| value(size, "val")?.parse::<f32>().ok())
        // Word counts in half points.
        .map(|half| half / 2.0);
    let after = child(styles.root_element(), "docDefaults")
        .and_then(|defaults| child(defaults, "pPrDefault"))
        .and_then(room_after);
    let mut note = Note {
        font,
        size,
        after,
        ..Default::default()
    };
    let text = part_of(archive, "word/document.xml").unwrap_or_default();
    let Ok(document) = Document::parse(&text) else {
        return note;
    };
    note.tables = tables(&document, &styles);
    let numbering = part_of(archive, "word/numbering.xml").unwrap_or_default();
    if let Ok(numbering) = Document::parse(&numbering) {
        let items = lists::items(&document, &styles, &numbering).into_iter();
        note.items = items.map(|(_, item)| item).collect();
    }
    note
}

/// The room under a paragraph as a style says it, in points; Word counts in twentieths.
fn room_after(style: Node) -> Option<f32> {
    let spacing = child(child(style, "pPr")?, "spacing")?;
    Some(value(spacing, "after")?.parse::<f32>().ok()? / 20.0)
}

/// What each table of the document takes from its style.
fn tables(document: &Document, styles: &Document) -> Vec<Table> {
    let draws = |style: Node| {
        let borders = child(child(style, "tblPr")?, "tblBorders")?;
        let mut lines = borders.children().filter_map(|side| value(side, "val"));
        Some(lines.any(|line| !matches!(line, "nil" | "none")))
    };
    document
        .descendants()
        .filter(|node| node.tag_name().name() == "tbl")
        .map(|table| {
            let style =
                child(table, "tblPr").and_then(|look| value(child(look, "tblStyle")?, "val"));
            let line: Vec<_> = line_of(styles, style).collect();
            Table {
                lined: line.iter().find_map(|style| draws(*style)).unwrap_or(false),
                after: line.iter().find_map(|style| room_after(*style)),
            }
        })
        .collect()
}

/// What Quick Look shows wrong or not at all in a workbook.
fn workbook_lacks(archive: &mut ZipArchive<File>) -> Vec<&'static str> {
    let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
    let mut lacks = Vec::new();
    let uncounted = names
        .iter()
        .filter(|name| name.starts_with("xl/worksheets/") && name.ends_with(".xml"))
        .any(|name| part_of(archive, name).is_some_and(|sheet| has_uncounted(&sheet)));
    if uncounted {
        lacks.push(
            "Some formulas here were never calculated and show as 0. \
             Save the file once in its own app to fill them in.",
        );
    }
    if names.iter().any(|name| name.starts_with("xl/charts/chart")) {
        lacks.push(CHARTS);
    }
    lacks
}

const CHARTS: &str = "Charts don't show here.";

/// Whether an older workbook has a chart: the record that begins one, of 16 bytes and version 6.
fn has_old_chart(book: &[u8]) -> bool {
    const BEGINS: [u8; 8] = [0x09, 0x08, 0x10, 0, 0, 0x06, 0x20, 0];
    book.windows(BEGINS.len()).any(|bytes| bytes == BEGINS)
}

/// What `textutil` leaves out of a file, or draws otherwise.
fn plain_lacks(file: &Path) -> Vec<&'static str> {
    let archive = File::open(file)
        .ok()
        .and_then(|file| ZipArchive::new(file).ok());
    let (pictures, tables) = if let Some(mut archive) = archive {
        let pictures = archive
            .file_names()
            .any(|name| name.starts_with("Pictures/"));
        let text = part_of(&mut archive, "content.xml").unwrap_or_default();
        (pictures, text.contains("<table:table "))
    } else {
        let text = std::fs::read(file).unwrap_or_default();
        let has = |word: &[u8]| text.windows(word.len()).any(|bytes| bytes == word);
        (has(b"\\pict"), has(b"\\trowd"))
    };
    let mut lacks = Vec::new();
    if pictures {
        lacks.push("Pictures don't show here.");
    }
    if tables {
        lacks.push("Tables may be laid out differently.");
    }
    lacks
}

/// Whether a cell has a formula and no result, as files written by a script do.
fn has_uncounted(sheet: &str) -> bool {
    sheet.split("<c ").skip(1).any(|cell| {
        let cell = cell.split("</c>").next().unwrap_or_default();
        let formula = cell.contains("<f>") || cell.contains("<f ");
        let result = cell
            .split_once("<v>")
            .is_some_and(|(_, result)| !result.starts_with("</v>"));
        // Text a formula gave may be empty, and says so with its type.
        formula && !result && !cell.contains("t=\"str\"")
    })
}

/// Writes the presentation to `to` with its notes named in its list of parts, and says whether
/// they were missing there. Quick Look gives up on such a file; PowerPoint does not mind, and
/// the library most scripts use writes them.
fn with_notes_named(file: &Path, to: &Path) -> std::io::Result<bool> {
    const LIST: &str = "ppt/presentation.xml";
    let mut archive = ZipArchive::new(File::open(file)?)?;
    let Some(list) = part_of(&mut archive, LIST) else {
        return Ok(false);
    };
    let notes = part_of(&mut archive, "ppt/_rels/presentation.xml.rels")
        .as_deref()
        .and_then(notes_of);
    let (Some(notes), Some((before, after)), false) = (
        notes,
        list.split_once("</p:sldMasterIdLst>"),
        list.contains("notesMasterIdLst"),
    ) else {
        return Ok(false);
    };
    let list = format!(
        "{before}</p:sldMasterIdLst><p:notesMasterIdLst>\
         <p:notesMasterId r:id=\"{notes}\"/></p:notesMasterIdLst>{after}"
    );
    let mut mended = zip::ZipWriter::new(File::create(to)?);
    for at in 0..archive.len() {
        let part = archive.by_index_raw(at)?;
        if part.name() == LIST {
            mended.start_file(LIST, zip::write::SimpleFileOptions::default())?;
            mended.write_all(list.as_bytes())?;
        } else {
            mended.raw_copy_file(part)?;
        }
    }
    mended.finish()?;
    Ok(true)
}

/// The id a presentation knows the layout of its notes by.
fn notes_of(parts: &str) -> Option<String> {
    let parts = Document::parse(parts).ok()?;
    parts
        .root_element()
        .children()
        .find(|part| value(*part, "Type").is_some_and(|kind| kind.ends_with("/notesMaster")))
        .and_then(|part| value(part, "Id"))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zipped(at: &Path, parts: &[(&str, &str)]) -> u64 {
        let mut zip = zip::ZipWriter::new(File::create(at).unwrap());
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        at.metadata().unwrap().len()
    }

    /// The file as the converter would leave it: its page and what is beside it, by name.
    fn gathered(name: &str, parts: &[(&str, &str)], made: &[(&str, &str)]) -> Office {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(name);
        let bytes = zipped(&file, parts);
        let made_in = tempfile::tempdir().unwrap();
        let folder = made_in.path().join(format!("{name}.qlpreview"));
        std::fs::create_dir(&folder).unwrap();
        for (name, text) in made {
            std::fs::write(folder.join(name), text).unwrap();
        }
        gather(&file, bytes, made_in).unwrap()
    }

    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

    // Failure cases: a table drawn with Word's own "Table Grid" loses its lines or gets rows too
    // tall, one that only lays text out gets some, and text in the document's default font shows
    // in another.
    #[test]
    fn a_letter_tells_its_font_and_what_its_tables_look_like() {
        let styles = format!(
            "<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr>\
             <w:rFonts w:asciiTheme=\"minorHAnsi\"/><w:sz w:val=\"23\"/></w:rPr></w:rPrDefault>\
             <w:pPrDefault><w:pPr><w:spacing w:after=\"160\"/></w:pPr></w:pPrDefault></w:docDefaults>\
             <w:style w:styleId=\"TableNormal\"><w:tblPr/></w:style>\
             <w:style w:styleId=\"TableGrid\"><w:basedOn w:val=\"TableNormal\"/>\
             <w:pPr><w:spacing w:after=\"0\" w:line=\"240\"/></w:pPr><w:tblPr><w:tblBorders>\
             <w:top w:val=\"single\"/></w:tblBorders></w:tblPr></w:style>\
             <w:style w:styleId=\"Mine\"><w:basedOn w:val=\"TableGrid\"/></w:style>\
             <w:style w:styleId=\"Bare\"><w:basedOn w:val=\"TableGrid\"/><w:tblPr><w:tblBorders>\
             <w:top w:val=\"nil\"/></w:tblBorders></w:tblPr></w:style></w:styles>"
        );
        let table = |style: &str| format!("<w:tbl><w:tblPr>{style}</w:tblPr></w:tbl>");
        let of = |id: &str| table(&format!("<w:tblStyle w:val=\"{id}\"/>"));
        let document = format!(
            "<w:document {W}><w:body>{}{}{}{}{}</w:body></w:document>",
            table(""),
            of("TableGrid"),
            of("Mine"),
            of("Bare"),
            of("Gone"),
        );
        let theme = "<a:theme xmlns:a=\"a\"><a:themeElements><a:fontScheme>\
                     <a:majorFont><a:latin typeface=\"Aptos Display\"/></a:majorFont>\
                     <a:minorFont><a:latin typeface=\"Aptos\"/></a:minorFont>\
                     </a:fontScheme></a:themeElements></a:theme>";
        let letter = gathered(
            "Thư.docx",
            &[
                ("word/styles.xml", &styles),
                ("word/document.xml", &document),
                ("word/theme/theme1.xml", theme),
            ],
            &[(
                PAGE,
                "<html><body><div class=\"s1\">Kính gửi\u{c}</div></body></html>",
            )],
        );
        assert_eq!(letter.kind, Kind::Letter);
        assert_eq!(letter.note.font.as_deref(), Some("Aptos"));
        assert_eq!(letter.note.size, Some(11.5));
        assert_eq!(letter.note.after, Some(8.0));
        let table = |lined, after| Table { lined, after };
        assert_eq!(
            letter.note.tables,
            [
                table(false, None),
                table(true, Some(0.0)),
                table(true, Some(0.0)),
                table(false, Some(0.0)),
                table(false, None),
            ]
        );
        let page = letter.page(0, "#eee", 1.5);
        assert!(page.starts_with("<meta name=\"rushdino\" content=\"{&quot;kind&quot;:&quot;letter&quot;,&quot;zoom&quot;:1.5,"), "{page}");
        assert!(page.ends_with("Kính gửi</div></body></html>"));
        assert!(!page.to_lowercase().contains("doctype"));
    }

    // Failure cases: a sheet's name shows as markup, another file is read through a tab or a
    // link, a sheet shows before its style is there, and a workbook made by a script shows zeros
    // nobody is told of.
    #[test]
    fn a_workbook_has_its_sheets_and_says_what_it_lacks() {
        let tab = |name: &str, page: &str| {
            format!(
                "<div class=\"TabViewItem\"><div class=\"TabHeader\">{name}</div>\
                 <a href=\"{page}\"></a></div>"
            )
        };
        let page = [
            tab("Ngân sách", "Attachment7.html"),
            tab("Q1 &amp; &lt;thử>", "Attachment5.html"),
            tab("Trộm", "Attachment/../../secret.html"),
            tab("Trộm", "../secret.html"),
        ]
        .concat();
        let made = [
            (PAGE, page.as_str()),
            (
                "Attachment5.html",
                "<link href=\"../secret.css\"><link href=\"Attachment9.css\">hai",
            ),
            (
                "Attachment7.html",
                "<link href=\"Attachment1.css\" rel=\"stylesheet\"><b>một</b>",
            ),
            ("Attachment1.css", "td > p { margin: 0 }"),
        ];
        let counted = "<row><c r=\"A1\"><f>B1+C1</f><v>3</v></c><c r=\"A2\" t=\"str\"><f>B2</f><v></v></c>\
                       <c r=\"A3\"><v>0</v></c></row>";
        let book = gathered(
            "Chi phí.xlsx",
            &[("xl/worksheets/sheet1.xml", counted)],
            &made,
        );
        let names: Vec<_> = book.parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["Ngân sách", "Q1 & <thử>"]);
        assert!(
            book.page(0, "#eee", 1.0)
                .ends_with("<style>td > p { margin: 0 }</style><b>một</b>")
        );
        assert_eq!(book.parts[1].text, made[1].1);
        assert_eq!(book.lacks, Vec::<&str>::new());

        for uncounted in [
            "<c r=\"A1\"><v>1</v></c><c r=\"A2\"><f>B1+C1</f><v></v></c>",
            "<c r=\"A2\"><f>B1+C1</f><v/></c>",
            "<c r=\"A2\"><f t=\"shared\" si=\"0\"/></c>",
        ] {
            assert!(has_uncounted(uncounted), "{uncounted}");
        }
        let script = gathered(
            "Máy viết.xlsx",
            &[
                ("xl/worksheets/sheet1.xml", counted),
                (
                    "xl/worksheets/sheet2.xml",
                    "<c r=\"D2\"><f>B2+C2</f><v></v></c>",
                ),
                ("xl/charts/chart1.xml", "<c/>"),
            ],
            &[(PAGE, "<table></table>")],
        );
        assert_eq!(script.lacks.len(), 2);
        assert_eq!(
            script.parts.len(),
            1,
            "a page without tabs is the one sheet"
        );
    }

    // Failure case: a picture or a chart is missing and nobody is told.
    #[test]
    fn older_formats_say_what_they_lack() {
        let dir = tempfile::tempdir().unwrap();
        let rtf = dir.path().join("a.rtf");
        let lacks = |text: &str| {
            std::fs::write(&rtf, text).unwrap();
            plain_lacks(&rtf).len()
        };
        assert_eq!(lacks("{\\rtf1 Xin}"), 0);
        assert_eq!(lacks("{\\rtf1 {\\pict\\pngblip 00}}"), 1);
        assert_eq!(
            lacks("{\\rtf1 {\\pict 00}\\trowd\\cellx900 a\\cell\\row}"),
            2
        );
        let odt = dir.path().join("a.odt");
        zipped(
            &odt,
            &[
                ("content.xml", "<table:table table:name=\"a\"/>"),
                ("Pictures/1.png", ""),
            ],
        );
        assert_eq!(plain_lacks(&odt).len(), 2);

        let sheet = [9, 8, 16, 0, 0, 6, 16, 0];
        let chart = [9, 8, 16, 0, 0, 6, 32, 0];
        assert!(!has_old_chart(&sheet));
        assert!(has_old_chart(&[&sheet[..], &chart[..]].concat()));
    }

    // Failure case: a presentation written by a script, with notes, does not open.
    #[test]
    fn a_presentation_gets_its_notes_named() {
        let dir = tempfile::tempdir().unwrap();
        let (file, mended) = (dir.path().join("a.pptx"), dir.path().join("b.pptx"));
        let rels = "<Relationships><Relationship Id=\"rId1\" Type=\"http://x/slideMaster\"/>\
                    <Relationship Id=\"rId10\" Type=\"http://x/notesMaster\"/></Relationships>";
        let list = |more: &str| {
            format!(
                "<p:presentation><p:sldMasterIdLst/><p:sldMasterIdLst></p:sldMasterIdLst>{more}<p:sldIdLst/></p:presentation>"
            )
        };
        let write = |list: &str, rels: &str| {
            zipped(
                &file,
                &[
                    ("ppt/slides/slide1.xml", "<slide/>"),
                    ("ppt/presentation.xml", list),
                    ("ppt/_rels/presentation.xml.rels", rels),
                ],
            );
        };
        write(&list(""), rels);
        assert!(with_notes_named(&file, &mended).unwrap());
        let mut archive = ZipArchive::new(File::open(&mended).unwrap()).unwrap();
        assert_eq!(
            part_of(&mut archive, "ppt/presentation.xml").unwrap(),
            list("<p:notesMasterIdLst><p:notesMasterId r:id=\"rId10\"/></p:notesMasterIdLst>")
        );
        assert_eq!(
            part_of(&mut archive, "ppt/slides/slide1.xml").unwrap(),
            "<slide/>"
        );
        // Nothing to mend: no notes, or named already.
        write(&list(""), "<Relationships/>");
        assert!(!with_notes_named(&file, &mended).unwrap());
        write(&list("<p:notesMasterIdLst/>"), rels);
        assert!(!with_notes_named(&file, &mended).unwrap());
    }

    // Failure case: a new macOS writes its pages another way, and nothing here is mended.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_writes_the_pages_this_mends() {
        const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
        const LINKS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
        const KINDS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const VND: &str = "application/vnd.openxmlformats-officedocument";
        let dir = tempfile::tempdir().unwrap();
        let types = |parts: &[(&str, &str)]| {
            let parts: String = parts
                .iter()
                .map(|(name, kind)| {
                    format!("<Override PartName=\"/{name}\" ContentType=\"{VND}.{kind}+xml\"/>")
                })
                .collect();
            format!(
                "<Types xmlns=\"{TYPES}\"><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
                 <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                 {parts}</Types>"
            )
        };
        let links = |to: &[(&str, &str)]| {
            let to: String = to
                .iter()
                .enumerate()
                .map(|(at, (kind, file))| {
                    format!(
                        "<Relationship Id=\"r{at}\" Type=\"{KINDS}/{kind}\" Target=\"{file}\"/>"
                    )
                })
                .collect();
            format!("<Relationships xmlns=\"{LINKS}\">{to}</Relationships>")
        };

        let letter = dir.path().join("Thư (1) #2.docx");
        let line = |look: &str, text: &str| {
            format!("<w:p><w:pPr>{look}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
        };
        let item = "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr>";
        let document = format!(
            "<w:document {W}><w:body>{}{}{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid>\
             <w:tr><w:tc><w:tcPr><w:tcW w:w=\"2000\" w:type=\"dxa\"/></w:tcPr>{}</w:tc></w:tr></w:tbl></w:body></w:document>",
            line("", "Kính gửi"),
            line(item, "Việc một"),
            line(item, "Việc hai"),
            line("", "Ô"),
        );
        let bytes = zipped(
            &letter,
            &[
                (
                    "[Content_Types].xml",
                    &types(&[
                        ("word/document.xml", "wordprocessingml.document.main"),
                        ("word/styles.xml", "wordprocessingml.styles"),
                        ("word/numbering.xml", "wordprocessingml.numbering"),
                    ]),
                ),
                (
                    "_rels/.rels",
                    &links(&[("officeDocument", "word/document.xml")]),
                ),
                (
                    "word/_rels/document.xml.rels",
                    &links(&[("styles", "styles.xml"), ("numbering", "numbering.xml")]),
                ),
                ("word/document.xml", &document),
                ("word/styles.xml", &format!("<w:styles {W}/>")),
                (
                    "word/numbering.xml",
                    &format!(
                        "<w:numbering {W}><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\">\
                         <w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/></w:lvl></w:abstractNum>\
                         <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>"
                    ),
                ),
            ],
        );
        let shown = read(&letter, bytes).unwrap();
        let text = &shown.parts[0].text;
        assert_eq!(shown.note.items.len(), 2);
        assert_eq!(text.matches("<div class=").count(), 1 + 2, "{text}");
        assert_eq!(text.matches("<table").count(), shown.note.tables.len());
        assert!(text.contains("<td><div style=\"max-width:"), "{text}");

        let book = dir.path().join("Chi phí.xlsx");
        const SHEETS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
        let sheet = |text: &str| {
            format!(
                "<worksheet {SHEETS}><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>{text}</t></is></c></row></sheetData></worksheet>"
            )
        };
        let bytes = zipped(
            &book,
            &[
                (
                    "[Content_Types].xml",
                    &types(&[
                        ("xl/workbook.xml", "spreadsheetml.sheet.main"),
                        ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet"),
                        ("xl/worksheets/sheet2.xml", "spreadsheetml.worksheet"),
                    ]),
                ),
                (
                    "_rels/.rels",
                    &links(&[("officeDocument", "xl/workbook.xml")]),
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    &links(&[
                        ("worksheet", "worksheets/sheet1.xml"),
                        ("worksheet", "worksheets/sheet2.xml"),
                    ]),
                ),
                (
                    "xl/workbook.xml",
                    &format!(
                        "<workbook {SHEETS} xmlns:r=\"{KINDS}\"><sheets><sheet name=\"Một\" sheetId=\"1\" r:id=\"r0\"/>\
                         <sheet name=\"Hai &amp; ba\" sheetId=\"2\" r:id=\"r1\"/></sheets></workbook>"
                    ),
                ),
                ("xl/worksheets/sheet1.xml", &sheet("đầu")),
                ("xl/worksheets/sheet2.xml", &sheet("sau")),
            ],
        );
        let shown = read(&book, bytes).unwrap();
        let names: Vec<_> = shown.parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["Một", "Hai & ba"]);
        for (part, text) in shown.parts.iter().zip(["đầu", "sau"]) {
            assert!(part.text.contains(text), "{}", part.text);
            assert!(!part.text.contains("<link"), "{}", part.text);
        }

        let note = dir.path().join("Ghi chú.rtf");
        std::fs::write(&note, "{\\rtf1 Xin ch\\u224 ?o}").unwrap();
        let shown = read(&note, 22).unwrap();
        assert!(shown.parts[0].text.contains("Xin chào"));
    }

    // Failure case: a presentation is read while it is half copied, and is said to be broken.
    #[test]
    fn is_whole_rejects_incomplete_zip_and_accepts_complete_or_non_zip_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Plan.pptx");
        let whole = |content: &[u8]| {
            std::fs::write(&file, content).unwrap();
            is_whole(&file, content.len() as u64).unwrap()
        };
        let mut zip = b"PK\x03\x04".to_vec();
        zip.extend([7; 200_000]);
        assert!(!whole(&zip));
        zip.extend(b"PK\x05\x06");
        zip.extend([0; 18]);
        assert!(whole(&zip));
        // An older format, and one with a password, are not zips.
        assert!(whole(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"));
        assert!(!whole(b""));
        assert!(is_whole(&dir.path().join("gone.docx"), 10).is_err());
    }
}
