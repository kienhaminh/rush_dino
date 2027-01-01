//! An Office file from the inside: a zip of XML parts that name each other by id.

use std::{
    collections::{BTreeMap, HashMap},
    io::{BufReader, Cursor, Read, Seek, Write as _},
};

// zip's deflate-flate2 feature needs our direct dependency to enable the Rust backend.
use flate2 as _;
use roxmltree::{Document, Node, ParsingOptions};
use zip::{CompressionMethod, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions};

use crate::{DocumentKind, INVALID, LOCKED, Problem, TOO_LARGE};

const MAX_PARTS: usize = 20_000;
/// The most read of all parts together, however small they are packed.
const MAX_UNPACKED: u64 = 256 * 1024 * 1024;
/// The most of one part that is held as a tree.
const MAX_TREE: u64 = 48 * 1024 * 1024;
/// The most elements and texts of a tree: a small one takes more memory than letters.
const MAX_NODES: u32 = 2_000_000;

/// The kind of the package in `source`, by the part every one of its kind has.
pub(crate) fn kind(source: impl Read + Seek) -> Option<DocumentKind> {
    let archive = ZipArchive::new(source).ok()?;
    let has = |start: &str| archive.file_names().any(|name| name.starts_with(start));
    if has("word/document") {
        Some(DocumentKind::Docx)
    } else if has("xl/worksheets/") || has("xl/workbook") {
        Some(DocumentKind::Xlsx)
    } else if has("ppt/slides/") || has("ppt/presentation") {
        Some(DocumentKind::Pptx)
    } else {
        None
    }
}

pub(crate) struct Package<R> {
    archive: ZipArchive<R>,
    left: u64,
    /// Parts as they are to be, by their names. Without a text, one that goes.
    changed: BTreeMap<String, Option<String>>,
}

/// A part another one uses.
pub(crate) struct Link {
    /// The last word of its type, such as "slide" or "comments".
    pub kind: String,
    /// The part's name in the package, or a web address.
    pub target: String,
    pub outside: bool,
}

pub(crate) type Links = HashMap<String, Link>;

impl<R: Read + Seek> Package<R> {
    pub(crate) fn open(mut source: R) -> Result<Self, Problem> {
        let mut head = [0; 8];
        source.rewind().map_err(|_| INVALID)?;
        if source.read_exact(&mut head).is_ok() && head == crate::OLD_OFFICE {
            return Err(LOCKED);
        }
        let archive = ZipArchive::new(source).map_err(|_| INVALID)?;
        if archive.len() > MAX_PARTS {
            return Err(TOO_LARGE);
        }
        Ok(Self {
            archive,
            left: MAX_UNPACKED,
            changed: BTreeMap::new(),
        })
    }

    /// Gives the part another text, or adds it.
    pub(crate) fn put(&mut self, name: &str, text: String) {
        self.changed.insert(name.to_owned(), Some(text));
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.changed.insert(name.to_owned(), None);
    }

    pub(crate) fn has(&self, start: &str) -> bool {
        self.archive
            .file_names()
            .any(|name| name.starts_with(start))
    }

    /// The file with its changes. Everything else in it stays as it is packed.
    pub(crate) fn save(mut self) -> Result<Vec<u8>, Problem> {
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for at in 0..self.archive.len() {
            let part = self.archive.by_index_raw(at).map_err(|_| INVALID)?;
            match self.changed.remove(part.name()) {
                None => out.raw_copy_file(part).map_err(|_| INVALID)?,
                Some(None) => {}
                Some(Some(text)) => {
                    let name = part.name().to_owned();
                    out.start_file(name, packed).map_err(|_| INVALID)?;
                    out.write_all(text.as_bytes()).map_err(|_| INVALID)?;
                }
            }
        }
        for (name, text) in self.changed {
            if let Some(text) = text {
                out.start_file(name, packed).map_err(|_| INVALID)?;
                out.write_all(text.as_bytes()).map_err(|_| INVALID)?;
            }
        }
        let file = out.finish().map_err(|_| INVALID)?;
        Ok(file.into_inner())
    }

    /// Hands the part to `with` as it unpacks. `None` when there is no such part.
    pub(crate) fn stream<T>(
        &mut self,
        name: &str,
        with: impl FnOnce(&mut dyn std::io::BufRead) -> Result<T, Problem>,
    ) -> Result<Option<T>, Problem> {
        if let Some(changed) = self.changed.get(name) {
            let changed = changed.as_deref().map(|text| with(&mut text.as_bytes()));
            return changed.transpose();
        }
        let part = match self.archive.by_name(name) {
            Ok(part) => part,
            Err(ZipError::FileNotFound) => return Ok(None),
            Err(_) => return Err(INVALID),
        };
        let mut part = BufReader::new(part.take(self.left));
        let made = with(&mut part);
        self.left = part.get_ref().limit();
        if self.left == 0 {
            return Err(TOO_LARGE);
        }
        made.map(Some)
    }

    /// The part's text, whichever way it is encoded.
    pub(crate) fn part(&mut self, name: &str) -> Result<Option<String>, Problem> {
        self.stream(name, |part| {
            let mut bytes = Vec::new();
            part.take(MAX_TREE + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| INVALID)?;
            if bytes.len() as u64 > MAX_TREE {
                return Err(TOO_LARGE);
            }
            Ok(decoded(bytes))
        })
    }

    /// The part's text, or nothing where a file does without it or it is broken.
    pub(crate) fn optional(&mut self, name: &str) -> Result<String, Problem> {
        match self.part(name) {
            Ok(text) => Ok(text.unwrap_or_default()),
            Err(problem) if problem == INVALID => Ok(String::new()),
            Err(problem) => Err(problem),
        }
    }

    /// What the part at `name` uses, by the ids it calls them.
    pub(crate) fn links(&mut self, name: &str) -> Result<Links, Problem> {
        let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
        let of = format!("{folder}/_rels/{file}.rels");
        let text = self.optional(of.trim_start_matches('/'))?;
        let Some(tree) = tree(&text) else {
            return Ok(Links::new());
        };
        let links = tree.root_element().children().filter_map(|link| {
            let outside = link.attribute("TargetMode") == Some("External");
            let target = link.attribute("Target")?;
            let kind = link.attribute("Type")?.rsplit('/').next()?.to_owned();
            let target = if outside {
                target.to_owned()
            } else {
                beside(folder, target)
            };
            Some((
                link.attribute("Id")?.to_owned(),
                Link {
                    kind,
                    target,
                    outside,
                },
            ))
        });
        Ok(links.collect())
    }

    /// The part the file is about, which is almost always at `usual`.
    pub(crate) fn main(&mut self, usual: &str) -> Result<String, Problem> {
        let mut links = self.links("")?.into_values();
        let main = links.find(|link| link.kind == "officeDocument" && !link.outside);
        Ok(main.map_or_else(|| usual.to_owned(), |link| link.target))
    }

    /// The names of the parts that begin with `start`, numbered ones in their order.
    pub(crate) fn names(&self, start: &str) -> Vec<String> {
        let number = |name: &str| {
            let digits: String = name.chars().filter(char::is_ascii_digit).collect();
            digits.parse::<u64>().unwrap_or(u64::MAX)
        };
        let mut names: Vec<_> = self
            .archive
            .file_names()
            .filter(|name| name.starts_with(start) && name.ends_with(".xml"))
            .filter(|name| !name[start.len()..].contains('/'))
            .map(str::to_owned)
            .collect();
        names.sort_by_key(|name| (number(name), name.clone()));
        names
    }
}

/// The name of the part a link leads to, from the folder of the part that has the link.
fn beside(folder: &str, target: &str) -> String {
    if let Some(whole) = target.strip_prefix('/') {
        return whole.to_owned();
    }
    let mut path: Vec<&str> = folder.split('/').filter(|step| !step.is_empty()).collect();
    for step in target.split('/') {
        match step {
            ".." => drop(path.pop()),
            "." | "" => {}
            step => path.push(step),
        }
    }
    path.join("/")
}

/// Word and Excel write UTF-8; some other programs write UTF-16.
fn decoded(bytes: Vec<u8>) -> String {
    let wide = |bytes: &[u8], of: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.as_chunks().0.iter().map(|b| of(*b)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
        },
    }
}

/// The part as a tree, or `None` when it is not whole XML.
pub(crate) fn tree(text: &str) -> Option<Document<'_>> {
    let options = ParsingOptions {
        nodes_limit: MAX_NODES,
        ..Default::default()
    };
    Document::parse_with_options(text.trim_start_matches('\u{feff}'), options).ok()
}

pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    children(node, name).next()
}

/// The children of this name, whatever namespace they are in: files differ in those.
pub(crate) fn children<'a, 'i, 'n>(
    node: Node<'a, 'i>,
    name: &'n str,
) -> impl Iterator<Item = Node<'a, 'i>> + use<'a, 'i, 'n> {
    node.children()
        .filter(move |child| child.tag_name().name() == name)
}

/// An attribute by its name, whatever namespace it is in.
pub(crate) fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

/// An attribute that is on when it is there, unless it says otherwise.
pub(crate) fn is_on(value: Option<&str>) -> bool {
    !matches!(value, Some("0" | "false" | "off" | "none"))
}
