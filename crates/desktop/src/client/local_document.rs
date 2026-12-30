//! PDF and Office files in My Space for bots: what they say, read in parts as other text is, and
//! how a page of a PDF looks.
use super::{local_disk, text_part};
use crate::{
    models::{
        media::{office, pdf},
        spaces::FileKind,
    },
    web_page::Seen,
};
use rushdino_documents::DocumentKind;
use std::{
    io::{BufReader, Read as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};

/// The largest file read.
const MAX_FILE: u64 = 256 * 1024 * 1024;
/// The most text taken from one file: about 4,000 pages.
const MAX_TEXT: usize = 8 * 1024 * 1024;
/// A line longer than this goes on in the next, so that a part of whole lines loses nothing.
const MAX_LINE: usize = 8 * 1024;

/// A file as it was when it was read: its place, then its id, size and revision.
type Version = (PathBuf, String, (String, u64, String));
/// The file read last. A bot asks for the parts of one file one after the other.
static LAST: Mutex<Option<(Version, Arc<str>)>> = Mutex::new(None);

/// Whether the file at `path` is one whose text has to be taken out of it, and that no text can be
/// written over.
pub(super) fn is_document(path: &str) -> bool {
    matches!(FileKind::from_name(path), FileKind::Pdf | FileKind::Office)
        || DocumentKind::from_name(path).is_some()
}

/// What the document at `path` says.
pub(super) fn text(root: &Path, path: &str) -> Result<Arc<str>, String> {
    let version = (
        root.to_owned(),
        path.to_owned(),
        local_disk::inspect(root, path)?,
    );
    {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, text)) = last.as_ref().filter(|(of, _)| *of == version) {
            return Ok(text.clone());
        }
    }
    if version.2.1 > MAX_FILE {
        return Err(too_large());
    }
    let source = BufReader::new(local_disk::file(root, path)?);
    let text = match rushdino_documents::read(source, Some(path), MAX_TEXT) {
        Some(document) => document?.text,
        None if FileKind::from_name(path) == FileKind::Office => older(root, path)?,
        None => return Err("This is not a file of the kind its name says".into()),
    };
    if local_disk::inspect(root, path)? != version.2 {
        return Err("File changed during read".into());
    }
    if local_disk::contains_secret(&text) {
        return Err("File contains private credentials".into());
    }
    let text: Arc<str> = text_part::wrapped(&text, MAX_LINE).into();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    *last = Some((version, text.clone()));
    Ok(text)
}

/// The text of a file that only the converters of macOS read, such as a .doc. They work on a copy.
fn older(root: &Path, path: &str) -> Result<String, String> {
    if !cfg!(target_os = "macos") {
        return Err(
            "This older kind of file is only read on a Mac. Saved as .docx, .xlsx or .pptx it is read here too"
                .into(),
        );
    }
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let copy = folder.path().join(name);
    let never = AtomicBool::new(false);
    local_disk::stage_render_source(root, path, &copy, Some(MAX_FILE), &never)?;
    let bytes = copy.metadata().map_err(|e| e.to_string())?.len();
    let mut text = office::read(&copy, bytes)?.text();
    if text.is_empty() {
        return Err(rushdino_documents::EMPTY.into());
    }
    text.truncate(text.floor_char_boundary(MAX_TEXT));
    Ok(text)
}

fn too_large() -> String {
    format!("File exceeds {} MiB", MAX_FILE / 1024 / 1024)
}

/// The line, from 0, where page, slide or sheet `number` begins.
pub(super) fn line_of_page(text: &str, number: u32) -> Result<usize, String> {
    let mut last = 0;
    for (at, line) in text.lines().enumerate() {
        let Some(mark) = line
            .strip_prefix("--- ")
            .and_then(|line| line.strip_suffix(" ---"))
        else {
            continue;
        };
        // "Page 3 of 12", "Slide 3 of 12 (hidden)" or "Sheet "Name" (3 of 12)".
        let found = mark.match_indices(" of ").find_map(|(at, _)| {
            let digits = mark[..at].rsplit([' ', '(']).next()?;
            digits.parse::<u32>().ok()
        });
        if found == Some(number) {
            return Ok(at);
        }
        last = last.max(found.unwrap_or(0));
    }
    Err(match last {
        0 => "The file has no pages, slides or sheets to go to: use offset".into(),
        last => format!("The file has {last} pages, slides or sheets, and no {number}"),
    })
}

fn read_pdf(root: &Path, path: &str) -> Result<pdf::Document, String> {
    // What a bot may not read it is not shown either. A scan has no text to ask.
    match text(root, path) {
        Err(why) if why.contains("private credentials") => return Err(why),
        _ => {}
    }
    let mut data = Vec::new();
    local_disk::file(root, path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_FILE {
        return Err(too_large());
    }
    pdf::of(data)
}

/// A thumbnail of the top of the paper, or the whole slide. Work off the UI
/// thread, and never hand a converter a path into the user's Space.
pub(super) fn cover(root: &Path, path: &str) -> Result<(Arc<gpui::RenderImage>, String), String> {
    let revision = local_disk::inspect(root, path)?;
    let mut page = if FileKind::from_name(path) == FileKind::Pdf {
        read_pdf(root, path)?.picture(0, 964.)?
    } else {
        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
        let copy = folder.path().join(crate::models::spaces::file_name(path));
        local_disk::stage_render_source(
            root,
            path,
            &copy,
            Some(MAX_FILE),
            &AtomicBool::new(false),
        )?;
        if let Err(why) = text(root, path)
            && why.contains("private credentials")
        {
            return Err(why);
        }
        office::cover(&copy).ok_or("No cover available")?
    };
    if revision != local_disk::inspect(root, path)? {
        return Err("File changed during preview".into());
    }
    if page.height() > page.width() {
        let height = (page.width() * 512 / 964).max(1);
        page = image::imageops::crop_imm(&page, 0, 0, page.width(), height).to_image();
    }
    Ok((crate::models::media::picture::drawable(page), revision.2))
}

/// Page `number` (from 1) of the PDF at `path`, `width` pixels wide, from `top` down.
pub(super) fn look(
    root: &Path,
    path: &str,
    number: u32,
    (width, height, top): (u32, u32, u32),
) -> Result<Seen, String> {
    let document = read_pdf(root, path)?;
    let count = document.pages.len();
    let index = number as usize - 1;
    if index >= count {
        return Err(format!("The PDF has {count} pages, and no page {number}"));
    }
    let page = document.picture(index, width as f32)?;
    let page_height = page.height();
    let top = top.min(page_height.saturating_sub(1));
    let height = height.min(page_height - top);
    let part = image::imageops::crop_imm(&page, 0, top, page.width(), height).to_image();
    let mut picture = std::io::Cursor::new(Vec::new());
    part.write_to(&mut picture, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(Seen {
        picture: picture.into_inner(),
        told: None,
        page_height,
        problems: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_documents::{minimal_pdf, office};

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        (folder, root)
    }

    fn letter(text: &str) -> Vec<u8> {
        let body = format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let document = format!("<w:document xmlns:w=\"w\"><w:body>{body}</w:body></w:document>");
        office(&[("word/document.xml", &document)])
    }

    // Failure cases: a saved change is not seen because the text was kept, a link leads out of
    // the folder, and a password in a contract is told.
    #[test]
    fn a_letter_is_read_as_it_is_now_and_only_from_the_folder() {
        let (_folder, root) = folder();
        let file = root.join("a.docx");
        std::fs::write(&file, letter("Bản một")).unwrap();
        assert_eq!(&*text(&root, "a.docx").unwrap(), "Bản một");
        assert_eq!(&*text(&root, "a.docx").unwrap(), "Bản một");
        std::fs::write(&file, letter("Bản thứ hai")).unwrap();
        assert_eq!(&*text(&root, "a.docx").unwrap(), "Bản thứ hai");

        std::fs::write(&file, letter("password: hunter2hunter2")).unwrap();
        assert!(text(&root, "a.docx").unwrap_err().contains("credentials"));
        std::fs::write(root.join("b.pdf"), "words").unwrap();
        assert!(text(&root, "b.pdf").unwrap_err().contains("its name says"));
        #[cfg(unix)]
        {
            let (_other, outside) = folder();
            std::fs::write(outside.join("c.docx"), letter("Outside")).unwrap();
            std::os::unix::fs::symlink(outside.join("c.docx"), root.join("c.docx")).unwrap();
            assert!(text(&root, "c.docx").is_err());
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn an_older_file_says_how_it_can_be_read() {
        let (_folder, root) = folder();
        std::fs::write(root.join("a.doc"), b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1").unwrap();
        assert!(text(&root, "a.doc").unwrap_err().contains(".docx"));
    }

    #[test]
    fn a_page_a_slide_and_a_sheet_are_found_by_number() {
        let text = "--- Page 1 of 12 ---\nof 3 ---\n--- Page 12 of 12 ---\n\
            --- Slide 2 of 9 (hidden) ---\n--- Sheet \"3 of a (kind\" (4 of 5, hidden) ---";
        assert_eq!(line_of_page(text, 1), Ok(0));
        assert_eq!(line_of_page(text, 12), Ok(2));
        assert_eq!(line_of_page(text, 2), Ok(3));
        assert_eq!(line_of_page(text, 4), Ok(4));
        assert!(line_of_page(text, 7).unwrap_err().contains("12"));
        assert!(line_of_page("no pages", 1).is_err());
    }

    // Failure cases: a page comes in the size of its paper and cannot be read, or the part under
    // the window cannot be reached.
    #[test]
    fn a_page_of_a_pdf_is_seen_whole_or_in_part() {
        let (_folder, root) = folder();
        std::fs::write(root.join("a.pdf"), minimal_pdf("Hello")).unwrap();
        let size = |seen: &Seen| {
            let picture = image::load_from_memory(&seen.picture).unwrap();
            (picture.width(), picture.height())
        };
        let (preview, _) = cover(&root, "a.pdf").unwrap();
        let bounds = preview.size(0);
        assert_eq!((bounds.width.0, bounds.height.0), (964, 512));
        assert!(preview.as_bytes(0).unwrap().iter().any(|&v| v < 128));
        let whole = look(&root, "a.pdf", 1, (1224, 1920, 0)).unwrap();
        assert_eq!((size(&whole), whole.page_height), ((1224, 1584), 1584));
        let end = look(&root, "a.pdf", 1, (1224, 1000, 1500)).unwrap();
        assert_eq!((size(&end), end.page_height), ((1224, 84), 1584));
        let ink = |seen: &Seen| {
            let picture = image::load_from_memory(&seen.picture).unwrap().to_luma8();
            picture.pixels().filter(|pixel| pixel.0[0] < 128).count()
        };
        assert!(ink(&whole) > 50 && ink(&end) == 0);
        assert!(look(&root, "a.pdf", 2, (1224, 900, 0)).is_err());
    }
}
