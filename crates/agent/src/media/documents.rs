//! The text of PDF and Office files attached to a chat or kept on the server, with the limits a
//! server that many people send files to needs.
use std::io::Cursor;

#[cfg(any(test, feature = "test-support"))]
pub use rushdino_documents::minimal_pdf;
pub use rushdino_documents::{detect_document, is_pdf_bytes, DocumentKind, ExtractedDocument};
use rushdino_documents::{read_as, INVALID, TOO_LARGE};

pub const MAX_OFFICE_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PDF_INPUT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_EXTRACTED_TEXT_BYTES: usize = 512 * 1024;

/// Extracts text from a PDF purely in memory.
/// Empty `text` is returned as `Ok` so callers can detect scanned/image-only PDFs.
pub fn extract_pdf_pure(bytes: &[u8]) -> Result<ExtractedDocument, &'static str> {
    if bytes.len() > MAX_PDF_INPUT_BYTES {
        return Err(TOO_LARGE);
    }
    if !is_pdf_bytes(bytes) {
        return Err(INVALID);
    }
    let source = Cursor::new(bytes);
    let mut document = read_as(DocumentKind::Pdf, source, MAX_EXTRACTED_TEXT_BYTES)?;
    if !document.has_text {
        document.text.clear();
    }
    Ok(document)
}

/// Counts `/Type /Page` (excluding `/Type /Pages`) object dictionaries as a lightweight page hint.
pub fn estimate_pdf_page_count(bytes: &[u8]) -> Option<u32> {
    let mut count = 0u32;
    let mut i = 0;
    while let Some(rel) = find_subslice(&bytes[i..], b"/Type") {
        let mut pos = i + rel + 5;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if bytes[pos..].starts_with(b"/Page") {
            let after = bytes.get(pos + 5).copied();
            if !matches!(
                after,
                Some(b's' | b'S' | b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9')
            ) {
                count = count.saturating_add(1);
            }
        }
        i = pos;
    }
    (count > 0).then_some(count)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Extracts text from an Office document, gracefully truncating at `max_output_bytes`. No archive
/// path is ever written to disk.
pub fn extract_office(
    kind: DocumentKind,
    bytes: &[u8],
    max_output_bytes: usize,
) -> Result<String, &'static str> {
    if bytes.len() > MAX_OFFICE_INPUT_BYTES {
        return Err(TOO_LARGE);
    }
    if kind == DocumentKind::Pdf {
        return Err(INVALID);
    }
    read_as(kind, Cursor::new(bytes), max_output_bytes).map(|document| document.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure case: a scan counts as text, and nobody looks at its pages.
    #[test]
    fn a_pdf_without_text_comes_back_empty_with_its_pages() {
        let scan = extract_pdf_pure(&minimal_pdf(" ")).unwrap();
        assert_eq!((scan.text.as_str(), scan.page_count), ("", Some(1)));
        let read = extract_pdf_pure(&minimal_pdf("Hello RushDino PDF")).unwrap();
        assert!(read.text.contains("Hello RushDino PDF"));
        assert_eq!(estimate_pdf_page_count(&minimal_pdf("a")), Some(1));
    }

    #[test]
    fn what_is_no_document_or_too_large_is_refused() {
        assert_eq!(extract_pdf_pure(b"not a pdf"), Err(INVALID));
        let pdf = [&b"%PDF-"[..], &vec![0; MAX_PDF_INPUT_BYTES]].concat();
        assert_eq!(extract_pdf_pure(&pdf), Err(TOO_LARGE));
        assert!(extract_office(DocumentKind::Docx, b"bad", 1024).is_err());
        let large = vec![0; MAX_OFFICE_INPUT_BYTES + 1];
        assert_eq!(
            extract_office(DocumentKind::Docx, &large, 1024),
            Err(TOO_LARGE)
        );
    }
}
