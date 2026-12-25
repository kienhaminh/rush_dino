//! Classify desktop catalog entries by path.

use serde::{Deserialize, Serialize};

/// What an entry of a Space holds, which decides how it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    /// A plain folder of the tree (never a bundle, which is [`FileKind::Canvas`]).
    Folder,
    /// A folder of frames: a `*.canvas`, or a deck of slides (`*.slides`).
    Canvas,
    Song,
    Video,
    Doc,
    #[serde(alias = "code")]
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
    Slides,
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
            Self::Slides => Some("slides"),
            Self::SvgFrame => Some("svg"),
            Self::Song => Some("song"),
            Self::Video => Some("rdvideo"),
            Self::Doc => Some("md"),
        }
    }
}

/// The folders that open as one file: a canvas, and a deck of slides.
const CANVAS_EXTENSIONS: [&str; 2] = [".canvas", ".slides"];

pub fn is_canvas_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    CANVAS_EXTENSIONS
        .iter()
        .any(|ext| lower.len() > ext.len() && lower.ends_with(ext))
}

/// Files that hold text in a format of their own: bots read them, and never write text over them.
pub fn is_document_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let extension = lower
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension);
    matches!(
        extension,
        "pdf"
            | "doc"
            | "docx"
            | "docm"
            | "dotx"
            | "rtf"
            | "odt"
            | "xls"
            | "xlsx"
            | "xlsm"
            | "xltx"
            | "ppt"
            | "pptx"
            | "pptm"
            | "ppsx"
            | "potx"
    )
}

/// The bundle `path` (relative, `/`-separated) is or sits in, as a relative path.
pub fn canvas_root(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let index = parts.iter().position(|part| is_canvas_name(part))?;
    Some(parts[..=index].join("/"))
}

/// The kind of the file at `path` (relative, `/`-separated), from its extension. A bundle,
/// and every file inside one, is a canvas.
pub fn kind_of(path: &str) -> FileKind {
    if canvas_root(path).is_some() {
        return FileKind::Canvas;
    }
    kind_by_extension(path)
}

fn kind_by_extension(path: &str) -> FileKind {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "dockerfile" | "makefile" | "justfile") {
        return FileKind::Text;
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
        | "lua" | "php" | "cs" | "dart" | "vue" | "svelte" | "tex" | "bib" | "diff" | "patch"
        | "txt" | "csv" | "tsv" | "log" | "rst" | "org" => FileKind::Text,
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

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
