//! What PDF, Word, Excel and PowerPoint files say, as text a bot can read. Pure Rust, in memory:
//! nothing in a file is run, fetched or written to disk.

use std::io::{Read, Seek, SeekFrom};

mod drawing;
mod edit;
mod package;
mod pdf;
mod slides;
pub mod word;
pub mod workbook;

pub use edit::rewrite;

#[cfg(any(test, feature = "test-support"))]
mod samples;
#[cfg(any(test, feature = "test-support"))]
pub use samples::{minimal_pdf, office};

/// Why a file could not be read, as a sentence for whoever asked.
pub type Problem = &'static str;

pub(crate) const INVALID: Problem = "Could not read this file.";
pub(crate) const TOO_LARGE: Problem = "This file is too large to extract.";
pub(crate) const LOCKED: Problem = "This file is locked with a password.";
pub const EMPTY: Problem = "No text could be extracted from this file.";

/// What every Office file from before 2007 starts with, and a newer one that has a password.
const OLD_OFFICE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// Tables in tables and groups in groups are followed this far down.
const MAX_DEPTH: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentKind {
    Pdf,
    Docx,
    Xlsx,
    Pptx,
}

impl DocumentKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Docx => "DOCX",
            Self::Xlsx => "XLSX",
            Self::Pptx => "PPTX",
        }
    }

    /// The kind of a file by its name.
    pub fn from_name(name: &str) -> Option<Self> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "docx" | "docm" | "dotx" => Some(Self::Docx),
            "xlsx" | "xlsm" | "xltx" => Some(Self::Xlsx),
            "pptx" | "pptm" | "ppsx" | "potx" => Some(Self::Pptx),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedDocument {
    pub kind: DocumentKind,
    pub text: String,
    /// The pages of a PDF, the slides of a deck.
    pub page_count: Option<u32>,
    /// Whether any page has text of its own. Without, as in a scan, `text` only says what the
    /// pages are.
    pub has_text: bool,
}

/// Whether `bytes` begin as a PDF does. A few stray bytes in front do no harm.
fn is_pdf_bytes(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    trimmed.trim_ascii_start().starts_with(b"%PDF-")
}

/// What kind of document `bytes` are. A name helps only where the file itself does not tell.
#[cfg(test)]
fn detect_document(bytes: &[u8], name_hint: Option<&str>) -> Option<DocumentKind> {
    detect(&mut std::io::Cursor::new(bytes), name_hint)
}

fn detect(source: &mut (impl Read + Seek), name_hint: Option<&str>) -> Option<DocumentKind> {
    let mut head = Vec::new();
    source.seek(SeekFrom::Start(0)).ok()?;
    source.take(1024).read_to_end(&mut head).ok()?;
    if is_pdf_bytes(&head) {
        return Some(DocumentKind::Pdf);
    }
    let named = name_hint.and_then(DocumentKind::from_name);
    if head.starts_with(OLD_OFFICE) {
        return named.filter(|kind| *kind != DocumentKind::Pdf);
    }
    if !head.starts_with(b"PK\x03\x04") {
        return None;
    }
    package::kind(source).or(named.filter(|kind| *kind != DocumentKind::Pdf))
}

/// The text of the document in `source`, at most `max_text` bytes of it, or `None` when it is no
/// document this crate knows. A PDF without any text, such as a scan, says so page by page.
pub fn read(
    mut source: impl Read + Seek,
    name_hint: Option<&str>,
    max_text: usize,
) -> Option<Result<ExtractedDocument, Problem>> {
    let kind = detect(&mut source, name_hint)?;
    Some(read_as(kind, source, max_text))
}

/// [`read`] for a file whose kind is known.
pub(crate) fn read_as(
    kind: DocumentKind,
    mut source: impl Read + Seek,
    max_text: usize,
) -> Result<ExtractedDocument, Problem> {
    let mut out = Written::new(max_text);
    let mut has_text = true;
    let page_count = if kind == DocumentKind::Pdf {
        let mut bytes = Vec::new();
        source
            .seek(SeekFrom::Start(0))
            .and_then(|_| source.read_to_end(&mut bytes))
            .map_err(|_| INVALID)?;
        let (pages, readable) = pdf::read(bytes, &mut out)?;
        has_text = readable > 0;
        Some(pages)
    } else {
        let mut package = package::Package::open(source)?;
        match kind {
            DocumentKind::Docx => word::read(&mut package, &mut out).map(|()| None)?,
            DocumentKind::Xlsx => workbook::read(&mut package, &mut out).map(|()| None)?,
            _ => slides::read(&mut package, &mut out).map(Some)?,
        }
    };
    let text = out.finish();
    if text.is_empty() {
        return Err(EMPTY);
    }
    Ok(ExtractedDocument {
        kind,
        text,
        page_count,
        has_text,
    })
}

/// The text so far, up to a limit.
pub(crate) struct Written {
    text: String,
    most: usize,
    full: bool,
}

impl Written {
    fn new(most: usize) -> Self {
        Self {
            text: String::new(),
            most,
            full: false,
        }
    }

    /// Whether there is no room for more: what follows would be lost.
    pub(crate) fn is_full(&self) -> bool {
        self.full
    }

    /// How much more fits.
    pub(crate) fn room(&self) -> usize {
        self.most.saturating_sub(self.text.len())
    }

    /// Adds `text` as lines of its own.
    pub(crate) fn line(&mut self, text: &str) {
        if self.full {
            return;
        }
        let room = self.most.saturating_sub(self.text.len() + 1);
        if text.len() > room {
            self.text.push_str(&text[..text.floor_char_boundary(room)]);
            self.full = true;
        } else {
            self.text.push_str(text);
        }
        self.text.push('\n');
    }

    /// An empty line, unless there is one.
    pub(crate) fn gap(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with("\n\n") {
            self.line("");
        }
    }

    fn finish(self) -> String {
        let clean = self.text.replace('\0', "");
        let text = clean.trim();
        if self.full && !text.is_empty() {
            format!("{text}\n\n[truncated at {} bytes]", self.most)
        } else {
            text.to_owned()
        }
    }
}

#[cfg(test)]
pub(crate) fn text_of(parts: &[(&str, &str)]) -> String {
    let file = std::io::Cursor::new(office(parts));
    match read(file, None, 1 << 20) {
        Some(Ok(document)) => document.text,
        other => panic!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    // Failure cases: a file with a wrong name is read as what the name says, plain text is
    // taken for a document, and an old or locked file is called broken.
    #[test]
    fn detect_document_uses_magic_bytes_over_extension_and_flags_locked_or_invalid() {
        let pdf = minimal_pdf("Xin chao");
        let slides = office(&[("ppt/presentation.xml", "<a/>")]);
        let old = [OLD_OFFICE, &[0; 64]].concat();
        for (bytes, name, kind) in [
            (&pdf[..], "a.docx", Some(DocumentKind::Pdf)),
            (&slides, "a.xlsx", Some(DocumentKind::Pptx)),
            (&old, "a.docx", Some(DocumentKind::Docx)),
            (&old, "a.doc", None),
            (b"plain", "a.pdf", None),
            (b"", "a.pdf", None),
        ] {
            assert_eq!(detect_document(bytes, Some(name)), kind, "{name}");
        }
        let locked = read(Cursor::new(&old), Some("a.docx"), 100);
        assert_eq!(locked, Some(Err(LOCKED)));
        assert_eq!(read(Cursor::new(&slides), None, 100), Some(Err(EMPTY)));
        let broken = read(
            Cursor::new(&office(&[("word/document.xml", "<a")])),
            None,
            100,
        );
        assert_eq!(broken, Some(Err(INVALID)));
    }

    // Failure cases: a text cut at its limit reads as if it were whole, or is cut inside a letter.
    #[test]
    fn read_truncates_utf8_cleanly_and_appends_truncation_notice() {
        let sheet = "<worksheet><sheetData><row><c t=\"inlineStr\"><is><t>ệệệệệệệệệệệệệệệệệệệệ</t></is></c></row></sheetData></worksheet>";
        let file = office(&[("xl/worksheets/sheet1.xml", sheet)]);
        let document = read(Cursor::new(file), None, 60).unwrap().unwrap();
        assert!(
            document.text.ends_with("ệ\n\n[truncated at 60 bytes]"),
            "{}",
            document.text
        );
    }
}
