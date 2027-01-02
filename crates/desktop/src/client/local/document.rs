//! PDF and Office files in Space: what they say as text and how their cover page looks.
use super::disk;
use crate::models::{
    media::{office, pdf},
    spaces::FileKind,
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
pub(in crate::client) fn is_document(path: &str) -> bool {
    matches!(FileKind::from_name(path), FileKind::Pdf | FileKind::Office)
        || DocumentKind::from_name(path).is_some()
}

/// What the document at `path` says.
pub(in crate::client) fn text(root: &Path, path: &str) -> Result<Arc<str>, String> {
    let version = (root.to_owned(), path.to_owned(), disk::inspect(root, path)?);
    {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, text)) = last.as_ref().filter(|(of, _)| *of == version) {
            return Ok(text.clone());
        }
    }
    if version.2.1 > MAX_FILE {
        return Err(too_large());
    }
    let source = BufReader::new(disk::file(root, path)?);
    let text = match rushdino_documents::read(source, Some(path), MAX_TEXT) {
        Some(document) => document?.text,
        None if FileKind::from_name(path) == FileKind::Office => older(root, path)?,
        None => return Err("This is not a file of the kind its name says".into()),
    };
    if disk::inspect(root, path)? != version.2 {
        return Err("File changed during read".into());
    }
    if disk::contains_secret(&text) {
        return Err("File contains private credentials".into());
    }
    let text: Arc<str> = wrapped(&text, MAX_LINE).into();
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
    disk::stage_render_source(root, path, &copy, Some(MAX_FILE), &never)?;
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

/// Wraps lines longer than `most` bytes at a nearby space without losing content.
fn wrapped(text: &str, most: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        while rest.trim_end_matches('\n').len() > most {
            let end = rest.floor_char_boundary(most);
            let space = rest[..end].rfind([' ', '\t']).filter(|at| at * 2 > most);
            let (now, then) = rest.split_at(space.map_or(end, |at| at + 1));
            out.push_str(now);
            out.push('\n');
            rest = then;
        }
        out.push_str(rest);
    }
    out
}

fn read_pdf(root: &Path, path: &str) -> Result<pdf::Document, String> {
    // What a bot may not read it is not shown either. A scan has no text to ask.
    match text(root, path) {
        Err(why) if why.contains("private credentials") => return Err(why),
        _ => {}
    }
    let mut data = Vec::new();
    disk::file(root, path)?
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
pub(in crate::client) fn cover(
    root: &Path,
    path: &str,
) -> Result<(Arc<gpui::RenderImage>, String), String> {
    let revision = disk::inspect(root, path)?;
    let mut page = if FileKind::from_name(path) == FileKind::Pdf {
        read_pdf(root, path)?.picture(0, 964.)?
    } else {
        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
        let copy = folder.path().join(crate::models::spaces::file_name(path));
        disk::stage_render_source(root, path, &copy, Some(MAX_FILE), &AtomicBool::new(false))?;
        if let Err(why) = text(root, path)
            && why.contains("private credentials")
        {
            return Err(why);
        }
        office::cover(&copy).ok_or("No cover available")?
    };
    if revision != disk::inspect(root, path)? {
        return Err("File changed during preview".into());
    }
    if page.height() > page.width() {
        let height = (page.width() * 512 / 964).max(1);
        page = image::imageops::crop_imm(&page, 0, 0, page.width(), height).to_image();
    }
    Ok((crate::models::media::picture::drawable(page), revision.2))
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
    fn document_text_refreshes_on_edit_and_rejects_secrets_spoofed_types_and_symlinks() {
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
    fn legacy_doc_file_returns_conversion_guidance_error() {
        let (_folder, root) = folder();
        std::fs::write(root.join("a.doc"), b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1").unwrap();
        assert!(text(&root, "a.doc").unwrap_err().contains(".docx"));
    }

    #[test]
    fn wrapped_breaks_long_utf8_lines_at_spaces_without_losing_content() {
        let text = format!("short\n{}\n{}\nend", "chữ và ".repeat(300), "đ".repeat(500));
        let out = wrapped(&text, 100);
        assert!(out.lines().all(|line| line.len() <= 100));
        assert_eq!(out.replace('\n', ""), text.replace('\n', ""));
        assert!(out.lines().nth(1).unwrap().ends_with("và "));
    }

    #[test]
    fn pdf_cover_renders_first_page_thumbnail() {
        let (_folder, root) = folder();
        std::fs::write(root.join("a.pdf"), minimal_pdf("Hello")).unwrap();
        let (preview, _) = cover(&root, "a.pdf").unwrap();
        let bounds = preview.size(0);
        assert_eq!((bounds.width.0, bounds.height.0), (964, 512));
        assert!(preview.as_bytes(0).unwrap().iter().any(|&v| v < 128));
    }
}
