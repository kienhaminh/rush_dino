//! An Office file: XML parts in a zip.
use std::borrow::Cow;
use std::io::{Cursor, Write as _};

use zip::write::SimpleFileOptions;

pub(super) const RELATIONS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

pub(super) struct Package {
    zip: zip::ZipWriter<Cursor<Vec<u8>>>,
    /// What each part is, for the list every reader starts from.
    types: String,
}

impl Package {
    pub fn new() -> Self {
        Self {
            zip: zip::ZipWriter::new(Cursor::default()),
            types: String::new(),
        }
    }

    /// Adds the part `name`, which is a `kind` of `application/vnd.openxmlformats-`.
    pub fn part(&mut self, name: &str, kind: &str, xml: &str) -> Result<(), String> {
        self.types.push_str(&format!(
            "<Override PartName=\"/{name}\" \
             ContentType=\"application/vnd.openxmlformats-{kind}+xml\"/>"
        ));
        self.file(name, format!("{HEAD}{xml}").as_bytes())
    }

    /// Adds what the part `of` refers to: each an id, a kind and where it is.
    pub fn relations(&mut self, of: &str, all: &[Relation]) -> Result<(), String> {
        let (folder, file) = of.rsplit_once('/').unwrap_or(("", of));
        let slash = if folder.is_empty() { "" } else { "/" };
        let mut xml = format!(
            "{HEAD}<Relationships \
             xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
        );
        for one in all {
            let outside = if one.outside {
                " TargetMode=\"External\""
            } else {
                ""
            };
            xml.push_str(&format!(
                "<Relationship Id=\"{}\" Type=\"{RELATIONS}/{}\" Target=\"{}\"{outside}/>",
                one.id,
                one.kind,
                escaped(&one.target)
            ));
        }
        xml.push_str("</Relationships>");
        self.file(&format!("{folder}{slash}_rels/{file}.rels"), xml.as_bytes())
    }

    pub fn file(&mut self, name: &str, content: &[u8]) -> Result<(), String> {
        self.zip
            .start_file(name, SimpleFileOptions::default())
            .map_err(|error| error.to_string())?;
        self.zip
            .write_all(content)
            .map_err(|error| error.to_string())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let pictures: String = ["png", "jpeg", "gif"]
            .map(|kind| format!("<Default Extension=\"{kind}\" ContentType=\"image/{kind}\"/>"))
            .concat();
        let types = format!(
            "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" \
             ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>{pictures}{}</Types>",
            self.types
        );
        self.file("[Content_Types].xml", types.as_bytes())?;
        let file = self.zip.finish().map_err(|error| error.to_string())?;
        Ok(file.into_inner())
    }
}

/// What a part refers to.
pub(super) struct Relation {
    pub id: String,
    pub kind: &'static str,
    pub target: String,
    pub outside: bool,
}

impl Relation {
    pub fn new(id: impl Into<String>, kind: &'static str, target: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            target: target.into(),
            outside: false,
        }
    }
}

/// `text` as XML holds it. What XML cannot hold at all is left out.
pub(super) fn escaped(text: &str) -> Cow<'_, str> {
    let odd = |c: char| matches!(c, '&' | '<' | '>' | '"') || !is_written(c);
    if !text.contains(odd) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if is_written(c) => out.push(c),
            _ => {}
        }
    }
    out.into()
}

fn is_written(c: char) -> bool {
    c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}') || matches!(c, '\t' | '\n' | '\r')
}

/// The text of one part of an Office file.
#[cfg(test)]
pub(super) fn part_of(file: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    std::io::read_to_string(zip.by_name(name).unwrap()).unwrap()
}
