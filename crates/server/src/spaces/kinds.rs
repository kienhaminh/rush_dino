//! File kinds: how a path in a Space is recognised (extension, or a `*.canvas` bundle folder),
//! what a new file of a kind starts as, and the pages and frames of a canvas.

use std::fs;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What an entry of a Space holds, which decides how it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    /// A plain folder of the tree (never a `*.canvas` bundle, which is [`FileKind::Canvas`]).
    Folder,
    Canvas,
    Song,
    Video,
    Doc,
    Code,
    Text,
    Image,
    Pdf,
    Audio,
    Footage,
    Other,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Canvas => "canvas",
            Self::Song => "song",
            Self::Video => "video",
            Self::Doc => "doc",
            Self::Code => "code",
            Self::Text => "text",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Audio => "audio",
            Self::Footage => "footage",
            Self::Other => "other",
        }
    }
}

/// The kinds the New menu and the `space` tool create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NewFileKind {
    /// An empty file with the operator's exact filename.
    File,
    Canvas,
    #[serde(rename = "svg_frame")]
    SvgFrame,
    Song,
    Video,
    Doc,
}

impl NewFileKind {
    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::File => None,
            Self::Canvas => Some("canvas"),
            Self::SvgFrame => Some("svg"),
            Self::Song => Some("song"),
            Self::Video => Some("rdvideo"),
            Self::Doc => Some("md"),
        }
    }
}

pub const CANVAS_EXTENSION: &str = ".canvas";

pub fn is_canvas_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.len() > CANVAS_EXTENSION.len() && lower.ends_with(CANVAS_EXTENSION)
}

/// The `*.canvas` bundle `path` (relative, `/`-separated) is or sits in, as a relative path.
pub fn canvas_root(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let index = parts.iter().position(|part| is_canvas_name(part))?;
    Some(parts[..=index].join("/"))
}

/// The kind of the file at `path` (relative, `/`-separated), from its extension. A `*.canvas`
/// folder, and every file inside one, is a canvas.
pub fn kind_of(path: &str) -> FileKind {
    if canvas_root(path).is_some() {
        return FileKind::Canvas;
    }
    kind_by_extension(path)
}

/// [`kind_of`] for a path known to be a regular file: a file that is itself named `*.canvas`
/// (an Obsidian JSON Canvas, say) is not a canvas bundle, though a file inside one is.
pub fn kind_of_file(path: &str) -> FileKind {
    match canvas_root(path) {
        Some(root) if root == path => kind_by_extension(path),
        _ => kind_of(path),
    }
}

fn kind_by_extension(path: &str) -> FileKind {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "dockerfile" | "makefile" | "justfile") {
        return FileKind::Code;
    }
    let Some((_, ext)) = lower.rsplit_once('.') else {
        return FileKind::Other;
    };
    match ext {
        "song" => FileKind::Song,
        "rdvideo" => FileKind::Video,
        "mov" | "mp4" | "m4v" | "webm" => FileKind::Footage,
        "md" | "markdown" | "mdx" => FileKind::Doc,
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "swift" | "kt"
        | "java" | "c" | "h" | "cc" | "cpp" | "hpp" | "rb" | "sql" | "css" | "scss" | "html"
        | "htm" | "xml" | "json" | "yaml" | "yml" | "toml" | "ini" | "sh" | "bash" | "zsh"
        | "lua" | "php" | "cs" | "dart" | "vue" | "svelte" | "tex" | "bib" | "diff" | "patch" => {
            FileKind::Code
        }
        "txt" | "csv" | "tsv" | "log" | "rst" | "org" => FileKind::Text,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "tiff" => {
            FileKind::Image
        }
        "pdf" => FileKind::Pdf,
        "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "aiff" | "aif" | "mid" | "midi" => {
            FileKind::Audio
        }
        _ => FileKind::Other,
    }
}

/// `name` with the kind's extension added when it does not end with it already.
pub fn with_extension(name: &str, kind: NewFileKind) -> String {
    let Some(ext) = kind.extension() else {
        return name.to_owned();
    };
    let suffix = format!(".{ext}");
    if name.to_ascii_lowercase().ends_with(&suffix) {
        name.to_owned()
    } else {
        format!("{name}{suffix}")
    }
}

/// The first text of a new song: RushDino's `.song` JSON, format version 1 (docs/features/music.md).
/// One sung voice (key, meter, tempo, notes with syllables, sections) and an arrangement (chords,
/// style, tracks with their mix).
pub fn empty_song(title: &str) -> String {
    let song = json!({
        "format": "rushdino.song",
        "version": 1,
        "title": title,
        "language": "vi",
        "key": "C major",
        "meter": "4/4",
        "tempo": 90,
        "sections": [],
        "notes": [],
        "chords": [],
        "style": null,
        "tracks": [
            { "part": "melody", "instrument": 0, "volume": 1.0, "mute": false, "solo": false }
        ]
    });
    let mut text = serde_json::to_string_pretty(&song).expect("song template serializes");
    text.push('\n');
    text
}

/// The first text of a new doc: its title as a heading.
pub fn empty_doc(title: &str) -> String {
    format!("# {title}\n")
}

/// A blank, editable canvas frame.
pub const EMPTY_SVG_FRAME: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"960\" height=\"640\" viewBox=\"0 0 960 640\">\n</svg>\n";

/// Frames directly in the canvas folder form this first page.
pub const ROOT_PAGE: &str = "Frames";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameKind {
    Svg,
    Html,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasFrame {
    /// Relative to the Space folder, `/`-separated, so it reads through the file route.
    pub path: String,
    pub page: String,
    pub name: String,
    pub kind: FrameKind,
    pub bytes: u64,
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasPage {
    /// The page's subfolder inside the canvas; empty for [`ROOT_PAGE`].
    pub folder: String,
    pub name: String,
    pub frames: Vec<CanvasFrame>,
}

fn frame_kind(file_name: &str) -> Option<(FrameKind, &str)> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    match ext.to_ascii_lowercase().as_str() {
        "svg" => Some((FrameKind::Svg, stem)),
        "html" => Some((FrameKind::Html, stem)),
        _ => None,
    }
}

/// The plain (not symlinked, not hidden) entries of `dir`, in name order.
fn plain_entries(dir: &Path) -> Vec<(String, fs::Metadata)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, fs::Metadata)> = read
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name.is_empty() || name.starts_with('.') {
                return None;
            }
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            (!meta.file_type().is_symlink()).then_some((name, meta))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn frames_in(dir: &Path, page: &str, prefix: &str) -> Vec<CanvasFrame> {
    plain_entries(dir)
        .into_iter()
        .filter(|(_, meta)| meta.is_file())
        .filter_map(|(file_name, meta)| {
            let (kind, stem) = frame_kind(&file_name)?;
            let modified_at = meta.modified().ok().map(|time| {
                DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Nanos, true)
            });
            Some(CanvasFrame {
                path: format!("{prefix}/{file_name}"),
                page: page.to_owned(),
                name: stem.to_owned(),
                kind,
                bytes: meta.len(),
                modified_at,
            })
        })
        .collect()
}

/// The pages of the canvas at `folder` (whose path in the Space is `rel`): its own frames first as
/// [`ROOT_PAGE`], then every direct subfolder that holds a frame, in name order. Hidden entries
/// and symlinks are ignored.
pub fn canvas_pages(folder: &Path, rel: &str) -> Vec<CanvasPage> {
    let mut pages = Vec::new();
    let root = frames_in(folder, ROOT_PAGE, rel);
    if !root.is_empty() {
        pages.push(CanvasPage {
            folder: String::new(),
            name: ROOT_PAGE.to_owned(),
            frames: root,
        });
    }
    for (name, meta) in plain_entries(folder) {
        if !meta.is_dir() {
            continue;
        }
        let frames = frames_in(&folder.join(&name), &name, &format!("{rel}/{name}"));
        if !frames.is_empty() {
            pages.push(CanvasPage {
                folder: name.clone(),
                name,
                frames,
            });
        }
    }
    pages
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
