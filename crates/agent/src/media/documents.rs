//! Pure-Rust, in-memory document detection and text extraction for PDF and Office files.
use std::io::{Cursor, Read};

pub const MAX_OFFICE_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_OFFICE_EXPANDED_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_PDF_INPUT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_EXTRACTED_TEXT_BYTES: usize = 512 * 1024;
const MAX_ZIP_ENTRIES: usize = 1024;

const INVALID: &str = "Could not read this file.";
const TOO_LARGE: &str = "This file is too large to extract.";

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedDocument {
    pub kind: DocumentKind,
    pub text: String,
    pub page_count: Option<u32>,
}

/// Returns `true` when `bytes` begins with a `%PDF-` header (allowing optional leading whitespace/BOM).
pub fn is_pdf_bytes(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    trimmed.trim_ascii_start().starts_with(b"%PDF-")
}

/// Detects PDF or OOXML (DOCX/XLSX/PPTX) documents from magic bytes and archive structure.
pub fn detect_document(bytes: &[u8], name_hint: Option<&str>) -> Option<DocumentKind> {
    if is_pdf_bytes(bytes) {
        return Some(DocumentKind::Pdf);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        if let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) {
            if archive.len() <= MAX_ZIP_ENTRIES {
                let mut has_docx = false;
                let mut has_xlsx = false;
                let mut has_pptx = false;
                for i in 0..archive.len() {
                    let Ok(entry) = archive.by_index(i) else {
                        return None;
                    };
                    let name = entry.name();
                    if name == "word/document.xml" {
                        has_docx = true;
                        break;
                    }
                    if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
                        has_xlsx = true;
                    } else if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
                        has_pptx = true;
                    }
                }
                if has_docx {
                    return Some(DocumentKind::Docx);
                }
                if has_xlsx {
                    return Some(DocumentKind::Xlsx);
                }
                if has_pptx {
                    return Some(DocumentKind::Pptx);
                }
            }
        }
        if let Some(ext) = name_hint
            .and_then(|n| n.rsplit_once('.'))
            .map(|(_, e)| e.to_ascii_lowercase())
        {
            return match ext.as_str() {
                "docx" => Some(DocumentKind::Docx),
                "xlsx" => Some(DocumentKind::Xlsx),
                "pptx" => Some(DocumentKind::Pptx),
                _ => None,
            };
        }
    }
    None
}

/// Extracts text from a PDF purely in memory, catching panics from malformed PDFs.
/// Empty `text` is returned as `Ok` so callers can detect scanned/image-only PDFs.
pub fn extract_pdf_pure(bytes: &[u8]) -> Result<ExtractedDocument, &'static str> {
    if bytes.len() > MAX_PDF_INPUT_BYTES {
        return Err(TOO_LARGE);
    }
    if !is_pdf_bytes(bytes) {
        return Err(INVALID);
    }
    let page_count = estimate_pdf_page_count(bytes);
    let extracted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem(bytes)
    }))
    .map_err(|_| INVALID)?
    .map_err(|_| INVALID)?;
    let trimmed = extracted.replace('\0', "").trim().to_owned();
    let text = truncate_utf8(&trimmed, MAX_EXTRACTED_TEXT_BYTES);
    Ok(ExtractedDocument {
        kind: DocumentKind::Pdf,
        text,
        page_count,
    })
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

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(max_bytes);
    format!(
        "{}\n\n[truncated at {max_bytes} bytes]",
        text[..end].trim_end()
    )
}

fn append_bounded(out: &mut String, value: &str, limit: usize) -> bool {
    if out.len().saturating_add(value.len()) <= limit {
        out.push_str(value);
        return false;
    }
    let remaining = limit.saturating_sub(out.len());
    if remaining > 0 {
        let end = value.floor_char_boundary(remaining);
        out.push_str(&value[..end]);
    }
    true
}

fn xml_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .collect()
}

fn trailing_number(name: &str, prefix: &str, suffix: &str) -> u32 {
    name.strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(suffix))
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(u32::MAX)
}

/// Extracts text from an OOXML document (`Docx`, `Xlsx`, `Pptx`), gracefully truncating at
/// `max_output_bytes`. No archive path is ever written to disk.
pub fn extract_office(
    kind: DocumentKind,
    bytes: &[u8],
    max_output_bytes: usize,
) -> Result<String, &'static str> {
    if bytes.len() > MAX_OFFICE_INPUT_BYTES {
        return Err(TOO_LARGE);
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(TOO_LARGE);
    }
    let mut total = 0u64;
    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| INVALID)?;
        total = total.checked_add(entry.size()).ok_or(TOO_LARGE)?;
        if total > MAX_OFFICE_EXPANDED_BYTES {
            return Err(TOO_LARGE);
        }
        names.push(entry.name().to_owned());
    }
    // Reject ambiguous duplicate parts. No archive path is ever written to disk.
    names.sort();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err(INVALID);
    }
    let mut read_part = |name: &str| -> Result<String, &'static str> {
        let entry = archive.by_name(name).map_err(|_| INVALID)?;
        let mut part = String::new();
        entry
            .take(MAX_OFFICE_EXPANDED_BYTES + 1)
            .read_to_string(&mut part)
            .map_err(|_| INVALID)?;
        if part.len() as u64 > MAX_OFFICE_EXPANDED_BYTES {
            return Err(TOO_LARGE);
        }
        Ok(part)
    };

    let mut out = String::new();
    let mut was_truncated = false;
    match kind {
        DocumentKind::Docx => {
            let xml = read_part("word/document.xml")?;
            let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
            let mut paragraph_end = 0;
            for paragraph in doc.descendants().filter(|n| {
                n.has_tag_name((
                    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
                    "p",
                ))
            }) {
                if paragraph.range().start < paragraph_end {
                    return Err(INVALID);
                }
                paragraph_end = paragraph.range().end;
                if append_bounded(&mut out, &xml_text(paragraph), max_output_bytes)
                    || append_bounded(&mut out, "\n", max_output_bytes)
                {
                    was_truncated = true;
                    break;
                }
            }
        }
        DocumentKind::Xlsx => {
            let shared_xml = if names.iter().any(|n| n == "xl/sharedStrings.xml") {
                Some(read_part("xl/sharedStrings.xml")?)
            } else {
                None
            };
            let mut shared = Vec::new();
            if let Some(xml) = &shared_xml {
                let doc = roxmltree::Document::parse(xml).map_err(|_| INVALID)?;
                for item in doc
                    .root_element()
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "si")
                {
                    shared.push(xml_text(item));
                }
            }
            let mut sheets: Vec<_> = names
                .iter()
                .filter(|n| {
                    n.starts_with("xl/worksheets/sheet")
                        && n.ends_with(".xml")
                        && !n["xl/worksheets/".len()..].contains('/')
                })
                .collect();
            if sheets.is_empty() {
                return Err(INVALID);
            }
            sheets.sort_by_key(|n| trailing_number(n.as_str(), "xl/worksheets/sheet", ".xml"));
            'sheets: for name in sheets {
                let xml = read_part(name)?;
                let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
                for row in doc
                    .descendants()
                    .filter(|n| n.is_element() && n.tag_name().name() == "row")
                {
                    let mut first = true;
                    for cell in row
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name() == "c")
                    {
                        if !first && append_bounded(&mut out, "\t", max_output_bytes) {
                            was_truncated = true;
                            break 'sheets;
                        }
                        first = false;
                        let typ = cell.attribute("t").unwrap_or("");
                        let value = if typ == "inlineStr" {
                            xml_text(cell)
                        } else {
                            let value = cell
                                .children()
                                .find(|n| n.is_element() && n.tag_name().name() == "v")
                                .and_then(|n| n.text())
                                .unwrap_or("");
                            if typ == "s" {
                                let index: usize = value.parse().map_err(|_| INVALID)?;
                                shared.get(index).ok_or(INVALID)?.clone()
                            } else {
                                value.to_owned()
                            }
                        };
                        if append_bounded(&mut out, &value, max_output_bytes) {
                            was_truncated = true;
                            break 'sheets;
                        }
                    }
                    if append_bounded(&mut out, "\n", max_output_bytes) {
                        was_truncated = true;
                        break 'sheets;
                    }
                }
            }
        }
        DocumentKind::Pptx => {
            let mut slides: Vec<_> = names
                .iter()
                .filter(|n| {
                    n.starts_with("ppt/slides/slide")
                        && n.ends_with(".xml")
                        && !n["ppt/slides/".len()..].contains('/')
                })
                .collect();
            if slides.is_empty() {
                return Err(INVALID);
            }
            slides.sort_by_key(|n| trailing_number(n.as_str(), "ppt/slides/slide", ".xml"));
            'slides: for (idx, name) in slides.iter().enumerate() {
                let slide_num = trailing_number(name.as_str(), "ppt/slides/slide", ".xml");
                let label = if slide_num == u32::MAX {
                    format!("--- Slide {} ---\n", idx + 1)
                } else {
                    format!("--- Slide {slide_num} ---\n")
                };
                if append_bounded(&mut out, &label, max_output_bytes) {
                    was_truncated = true;
                    break;
                }
                let xml = read_part(name)?;
                let doc = roxmltree::Document::parse(&xml).map_err(|_| INVALID)?;
                let mut para_end = 0;
                for paragraph in doc.descendants().filter(|n| {
                    n.is_element()
                        && n.tag_name().name() == "p"
                        && n.tag_name().namespace()
                            == Some("http://schemas.openxmlformats.org/drawingml/2006/main")
                }) {
                    if paragraph.range().start < para_end {
                        continue;
                    }
                    para_end = paragraph.range().end;
                    let text = xml_text(paragraph);
                    if text.trim().is_empty() {
                        continue;
                    }
                    if append_bounded(&mut out, &text, max_output_bytes)
                        || append_bounded(&mut out, "\n", max_output_bytes)
                    {
                        was_truncated = true;
                        break 'slides;
                    }
                }
                if append_bounded(&mut out, "\n", max_output_bytes) {
                    was_truncated = true;
                    break;
                }
            }
        }
        DocumentKind::Pdf => return Err(INVALID),
    }

    let cleaned = out.replace('\0', "");
    let text = cleaned.trim();
    if text.is_empty() {
        return Err("No text could be extracted from this file.");
    }
    if was_truncated {
        Ok(format!("{text}\n\n[truncated at {max_output_bytes} bytes]"))
    } else {
        Ok(text.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            zip.start_file(
                *name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    pub(crate) fn minimal_pdf(text: &str) -> Vec<u8> {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        let stream = format!("BT /F1 12 Tf 72 720 Td ({escaped}) Tj ET");
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_owned(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_owned(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /MediaBox [0 0 612 792] /Contents 5 0 R >>\nendobj\n".to_owned(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_owned(),
            format!(
                "5 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
                stream.len()
            ),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for obj in &objects {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj.as_bytes());
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets[1..] {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn extracts_docx_xlsx_and_pptx_and_detects_kinds() {
        let docx = archive(&[(
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello &amp; world</w:t></w:r></w:p></w:body></w:document>"#,
        )]);
        assert_eq!(detect_document(&docx, None), Some(DocumentKind::Docx));
        assert_eq!(
            extract_office(DocumentKind::Docx, &docx, 32 * 1024).unwrap(),
            "Hello & world"
        );

        let xlsx = archive(&[
            ("xl/sharedStrings.xml", "<sst><si><t>Shared</t></si></sst>"),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><row><c t="s"><v>0</v></c><c t="inlineStr"><is><t>Inline</t></is></c><c><v>42</v></c></row></worksheet>"#,
            ),
        ]);
        assert_eq!(detect_document(&xlsx, None), Some(DocumentKind::Xlsx));
        assert_eq!(
            extract_office(DocumentKind::Xlsx, &xlsx, 32 * 1024).unwrap(),
            "Shared\tInline\t42"
        );

        let pptx = archive(&[
            (
                "ppt/slides/slide2.xml",
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Second slide</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>First slide</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
            ),
        ]);
        assert_eq!(detect_document(&pptx, None), Some(DocumentKind::Pptx));
        let slides = extract_office(DocumentKind::Pptx, &pptx, 32 * 1024).unwrap();
        assert!(slides.contains("--- Slide 1 ---\nFirst slide"));
        assert!(slides.contains("--- Slide 2 ---\nSecond slide"));
        assert!(slides.find("First slide").unwrap() < slides.find("Second slide").unwrap());
    }

    #[test]
    fn extracts_pdf_pure_and_rejects_malformed_or_oversized_inputs() {
        let pdf = minimal_pdf("Hello RushDino PDF");
        assert_eq!(detect_document(&pdf, None), Some(DocumentKind::Pdf));
        let extracted = extract_pdf_pure(&pdf).unwrap();
        assert_eq!(extracted.kind, DocumentKind::Pdf);
        assert_eq!(extracted.page_count, Some(1));
        assert!(
            extracted.text.contains("Hello RushDino PDF"),
            "unexpected pdf text: {:?}",
            extracted.text
        );

        assert_eq!(extract_pdf_pure(b"not a pdf"), Err(INVALID));
        assert!(extract_office(DocumentKind::Docx, b"bad", 1024).is_err());
        assert!(extract_office(
            DocumentKind::Docx,
            &archive(&[("word/document.xml", "<bad")]),
            1024
        )
        .is_err());
        assert_eq!(
            extract_office(
                DocumentKind::Docx,
                &vec![0; MAX_OFFICE_INPUT_BYTES + 1],
                1024
            ),
            Err(TOO_LARGE)
        );
        let large = "a".repeat(MAX_OFFICE_EXPANDED_BYTES as usize + 1);
        assert_eq!(
            extract_office(
                DocumentKind::Docx,
                &archive(&[("word/document.xml", &large)]),
                1024
            ),
            Err(TOO_LARGE)
        );
    }
}
