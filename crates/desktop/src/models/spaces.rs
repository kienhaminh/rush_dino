//! Folder Spaces (`/api/spaces/*`): a Space is a real folder on disk holding files of many
//! kinds. Its screen lists the folder tree and who is present;
//! each file opens as a page with a team chat.

use rushdino_documents::DocumentKind;
use serde::{Deserialize, Serialize};

/// My Space uses a stable ID. Only the desktop knows its absolute path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSpace {
    pub id: String,
    pub name: String,
    /// The folder's absolute path.
    pub path: String,
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl FolderSpace {
    /// Reserved by PUT /api/spaces/personal. Display names are mutable and need not be unique.
    pub const PERSONAL_ID: &'static str = "00000000-0000-4000-8000-000000000001";

    pub fn is_personal(&self) -> bool {
        self.id == Self::PERSONAL_ID
    }
}

/// What kind of entry a tree path holds, which decides its icon and how it opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Folder,
    Canvas,
    /// A canvas whose frames are shown one after the other. Its name tells it from the others: to
    /// the server it is one of them.
    #[serde(rename(serialize = "canvas"), skip_deserializing)]
    Slides,
    Song,
    Video,
    Doc,
    #[serde(alias = "code")]
    Text,
    /// Rows and columns in a text file. To the server it is one like any other.
    #[serde(rename(serialize = "text"), skip_deserializing)]
    Table,
    Image,
    Pdf,
    /// Word, Excel, PowerPoint and what is like them. The server knows it as any other file, and
    /// one of before this kind would refuse a name it does not know.
    #[serde(rename(serialize = "other"), skip_deserializing)]
    Office,
    Audio,
    Footage,
    #[default]
    #[serde(other)]
    Other,
}

impl FileKind {
    /// A file's kind by its extension, for a path the tree has not listed yet.
    pub fn from_name(path: &str) -> Self {
        let name = file_name(path);
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "dockerfile" | "makefile" | "justfile") {
            return Self::Text;
        }
        let Some((_, ext)) = lower.rsplit_once('.') else {
            return Self::Other;
        };
        match ext {
            "canvas" => Self::Canvas,
            "slides" => Self::Slides,
            "song" => Self::Song,
            "rdvideo" => Self::Video,
            "mov" | "mp4" | "m4v" | "webm" => Self::Footage,
            "md" | "markdown" | "mdx" => Self::Doc,
            "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "swift" | "kt"
            | "java" | "c" | "h" | "cc" | "cpp" | "hpp" | "rb" | "sql" | "css" | "scss"
            | "html" | "htm" | "xml" | "json" | "yaml" | "yml" | "toml" | "ini" | "sh" | "bash"
            | "zsh" | "lua" | "php" | "cs" | "dart" | "vue" | "svelte" | "tex" | "bib" | "diff"
            | "patch" | "txt" | "log" | "rst" | "org" => Self::Text,
            "csv" | "tsv" => Self::Table,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "tiff" => {
                Self::Image
            }
            "pdf" => Self::Pdf,
            "doc" | "docx" | "rtf" | "odt" | "ppt" | "pptx" | "xls" | "xlsx" => Self::Office,
            "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "aiff" | "aif" | "mid" | "midi" => {
                Self::Audio
            }
            _ => Self::Other,
        }
    }

    /// The kind of the entry at `path`, when all that is known of it is a kind as servers name
    /// them, which have fewer.
    pub fn of(self, path: &str) -> Self {
        match (self, Self::from_name(path)) {
            (Self::Other, Self::Office) => Self::Office,
            (Self::Canvas, Self::Slides) => Self::Slides,
            (Self::Text, Self::Table) => Self::Table,
            _ => self,
        }
    }

    /// A folder whose pages and drawings run side by side, or one after the other.
    pub fn holds_frames(self) -> bool {
        matches!(self, Self::Canvas | Self::Slides)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Canvas => "Canvas",
            Self::Slides => "Slides",
            Self::Song => "Song",
            Self::Video => "Video",
            Self::Doc => "Doc",
            Self::Text => "Text",
            Self::Table => "Table",
            Self::Image => "Image",
            Self::Pdf => "PDF",
            Self::Office => "Office",
            Self::Audio => "Audio",
            Self::Footage => "Video source",
            Self::Other => "File",
        }
    }

    /// Kinds with a page in the app: an editor, or a viewer for media (the rest are only shown
    /// in Finder).
    pub fn opens_as_page(self) -> bool {
        match self {
            Self::Folder | Self::Other => false,
            // What turns them into pages is part of macOS.
            Self::Office => cfg!(target_os = "macos"),
            _ => true,
        }
    }

    /// The filter tab a kind falls under on the Space screen.
    pub fn filter(self) -> FileFilter {
        match self {
            Self::Canvas => FileFilter::Canvas,
            Self::Song => FileFilter::Songs,
            Self::Doc | Self::Text | Self::Table | Self::Pdf | Self::Office | Self::Slides => {
                FileFilter::Docs
            }
            Self::Image | Self::Audio | Self::Video | Self::Footage => FileFilter::Media,
            Self::Folder => FileFilter::All,
            Self::Other => FileFilter::Other,
        }
    }
}

/// The kinds the New menu creates from an empty template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NewFileKind {
    #[serde(rename = "svg_frame")]
    SvgFrame,
    File,
    Canvas,
    Slides,
    Song,
    Video,
    Doc,
    Table,
}

impl NewFileKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::SvgFrame => "Frame",
            Self::File => "File",
            Self::Canvas => "Canvas",
            Self::Slides => "Slides",
            Self::Song => "Song",
            Self::Video => "Video",
            Self::Doc => "Doc",
            Self::Table => "Table",
        }
    }

    /// The name a new file starts with, before the user renames it.
    pub fn default_name(self) -> &'static str {
        match self {
            Self::SvgFrame => "Frame.svg",
            Self::File => "Untitled.txt",
            Self::Canvas => "Untitled.canvas",
            Self::Slides => "Untitled.slides",
            Self::Song => "Untitled.song",
            Self::Video => "Untitled.rdvideo",
            Self::Doc => "Untitled.md",
            Self::Table => "Untitled.csv",
        }
    }

    /// The first free name in `parent`: "Untitled.md", then "Untitled 2.md", and so on.
    pub fn free_name(self, entries: &[TreeEntry], parent: &str) -> String {
        let (stem, ext) = self
            .default_name()
            .rsplit_once('.')
            .unwrap_or((self.default_name(), ""));
        let taken = |name: &str| {
            let path = join_path(parent, name).to_lowercase();
            entries.iter().any(|e| e.path.to_lowercase() == path)
        };
        (1..)
            .map(|n| {
                if n == 1 {
                    format!("{stem}.{ext}")
                } else {
                    format!("{stem} {n}.{ext}")
                }
            })
            .find(|name| !taken(name))
            .unwrap_or_default()
    }
}

/// The Space screen's filter tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FileFilter {
    #[default]
    All,
    Canvas,
    Songs,
    Docs,
    Media,
    Other,
}

impl FileFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Docs,
        Self::Media,
        Self::Canvas,
        Self::Songs,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Canvas => "Canvases",
            Self::Songs => "Songs",
            Self::Docs => "Documents",
            Self::Media => "Media",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCheck {
    #[serde(default)]
    pub kind: String,
    pub id: String,
    pub path: String,
    pub device: String,
    pub running: bool,
}
impl PendingCheck {
    pub fn label(&self) -> String {
        if self.running {
            format!(
                "{} {}",
                match self.kind.as_str() {
                    "read" => "Reading",
                    "frames" => "Looking at",
                    "sound" => "Listening to",
                    "extract" => "Taking the sound out of",
                    "render" => "Rendering",
                    "create" => "Creating",
                    _ => "Checking",
                },
                file_name(&self.path)
            )
        } else {
            format!("Waiting for {} ({})", self.device, file_name(&self.path))
        }
    }
}

/// The folder that is one canvas or one deck of slides, by its name.
fn is_board_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, _)| !stem.is_empty())
        && FileKind::from_name(name).holds_frames()
}

/// If `path` names a canvas or a deck, or something in one (`Deck.slides/hero.svg`), the path of
/// that folder.
pub fn board_root(path: &str) -> Option<&str> {
    let mut end = 0;
    for segment in path.split('/') {
        let next = end + segment.len();
        if is_board_name(segment) {
            return Some(&path[..next]);
        }
        end = next + 1;
    }
    None
}

/// One path in a Space's tree. A `*.canvas` or `*.slides` folder is one entry of that kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeEntry {
    #[serde(default)]
    pub pending_check: Option<PendingCheck>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub needs_relink: bool,
    #[serde(skip)]
    pub local_available: bool,
    #[serde(skip)]
    pub local_owner: bool,
    /// Relative to the Space folder, `/`-separated.
    pub path: String,
    pub kind: FileKind,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified_at: Option<String>,
    /// Entries directly inside a folder.
    #[serde(default)]
    pub child_count: Option<u64>,
    /// Who changed it last: a bot's name or "You".
    #[serde(default)]
    pub last_editor: Option<String>,
}

impl TreeEntry {
    pub fn name(&self) -> &str {
        file_name(&self.path)
    }

    pub fn parent(&self) -> &str {
        parent_path(&self.path)
    }

    pub fn is_folder(&self) -> bool {
        self.kind == FileKind::Folder
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceTree {
    #[serde(default)]
    pub space: Option<FolderSpace>,
    #[serde(default)]
    pub entries: Vec<TreeEntry>,
    #[serde(default)]
    pub truncated: bool,
}

/// A bot working in the Space now: in a chat, or in one of its files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacePresence {
    pub bot_id: String,
    /// The server sends `null` for a bot without a display name.
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_name: String,
    /// The file it works in; `None` when it works from a chat.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub conversation_title: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub state: String,
}

/// A file opened on its own page: where its attachments are kept and the group its team works
/// in, which a file pinned to an old server folder does not have.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceFile {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub kind: FileKind,
    pub conversation_id: String,
    #[serde(default)]
    pub group_id: Option<String>,
}

/// A field the server may send as `null`, read as its default.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// `files/open` and `files/detail`: the file and the check it waits for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDetail {
    #[serde(default)]
    pub pending_check: Option<PendingCheck>,
    pub file: SpaceFile,
}

/// One file's text, or that it is binary or cut short.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileBody {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub content: Option<String>,
    /// The version a save names as `expectedModifiedAt`, so it never overwrites a newer one.
    #[serde(default)]
    pub modified_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    #[serde(default)]
    pub kind: FileKind,
    pub file: FileBody,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMessageRequest {
    pub path: String,
    pub message: String,
    /// The message of the file's chat it answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

/// Who a page's version came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedBy {
    You,
    /// The bot's id.
    Bot(String),
    /// Something other than RushDino wrote the file.
    Elsewhere,
}

/// One save of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageVersion {
    pub id: String,
    pub saved_at: String,
    pub by: SavedBy,
    pub size: u64,
}

/// Whether the file at `path` is a page: it opens running, not as text.
pub fn is_page(path: &str) -> bool {
    file_name(path).rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && (ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
    })
}

/// Whether the file at `path` is a Word, Excel or PowerPoint file that can be changed here.
pub fn is_office(path: &str) -> bool {
    DocumentKind::from_name(path).is_some_and(|kind| kind != DocumentKind::Pdf)
}

/// Whether what the file held after each save is kept: pages, tables, Office files, and the frames
/// of a canvas.
pub fn has_versions(path: &str) -> bool {
    let frame = path.to_ascii_lowercase();
    is_page(path)
        || is_office(path)
        || matches!(FileKind::from_name(path), FileKind::Doc | FileKind::Table)
        || (frame.ends_with(".svg") && frame.contains(".canvas/"))
}

/// The last segment of a `/`-separated path.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// A file's name without its extension; a name that is all extension stays whole.
pub fn file_stem(path: &str) -> &str {
    let name = file_name(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Everything before the last segment; empty at the Space root.
pub fn parent_path(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent)
}

/// `parent/name`, or `name` at the root.
pub fn join_path(parent: &str, name: &str) -> String {
    let parent = parent.trim_matches('/');
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

/// A folder name the user typed is usable: a safe, visible, cross-platform single path segment.
/// Rejects empty strings, leading/trailing whitespace, trailing dots, control chars,
/// path separators, `:`, hidden dotfiles, Windows reserved device names, and private/secret names.
pub fn valid_entry_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or(&lower).trim_end();
    !name.is_empty()
        && name.len() <= 255
        && name == name.trim()
        && !name.ends_with('.')
        && !name.chars().any(char::is_control)
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.starts_with('.')
        && !matches!(
            stem,
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
        && !matches!(
            lower.as_str(),
            "node_modules"
                | "vendor"
                | "target"
                | "__pycache__"
                | "cache"
                | "caches"
                | "credentials"
                | "credentials.json"
                | "secrets"
                | "secret"
                | "password"
                | "passwords"
                | "secrets.json"
                | "id_rsa"
                | "id_ed25519"
        )
        && ![
            "credentials.",
            "secrets.",
            "secret.",
            "password.",
            "passwords.",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        && !lower.ends_with(".pem")
        && !lower.ends_with(".key")
        && !lower.ends_with(".p12")
        && !lower.ends_with(".pfx")
}

/// A direct child folder and up to two of its immediate children's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPreview<'a> {
    pub entry: &'a TreeEntry,
    pub sample: Vec<&'a str>,
}

/// The current folder's direct contents and subtree file counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderContents<'a> {
    pub folders: Vec<FolderPreview<'a>>,
    pub files: Vec<&'a TreeEntry>,
    pub counts: Vec<(FileFilter, usize)>,
}

/// Project a folder without cloning entries or scanning the tree for each preview.
pub fn folder_contents<'a>(
    entries: &'a [TreeEntry],
    parent: &str,
    filter: FileFilter,
) -> FolderContents<'a> {
    let parent = parent.trim_matches('/');
    let mut folders = Vec::new();
    let mut files = Vec::new();
    let mut children: std::collections::HashMap<&str, Vec<&TreeEntry>> =
        std::collections::HashMap::new();
    let mut totals = [0usize; FileFilter::ALL.len()];
    for entry in entries {
        let relative = if parent.is_empty() {
            Some(entry.path.as_str())
        } else {
            entry
                .path
                .strip_prefix(parent)
                .and_then(|path| path.strip_prefix('/'))
        };
        let Some(relative) = relative.filter(|path| !path.is_empty()) else {
            continue;
        };
        let direct = !relative.contains('/');
        if entry.is_folder() {
            if direct && filter == FileFilter::All {
                folders.push(entry);
            }
        } else {
            totals[0] += 1;
            if let Some(index) = FileFilter::ALL
                .iter()
                .position(|kind| *kind == entry.kind.filter())
                && index != 0
            {
                totals[index] += 1;
            }
            if (filter == FileFilter::All && direct)
                || (filter != FileFilter::All && entry.kind.filter() == filter)
            {
                files.push(entry);
            }
        }
        if filter == FileFilter::All
            && !direct
            && relative
                .split_once('/')
                .is_some_and(|(_, rest)| !rest.contains('/'))
        {
            children.entry(entry.parent()).or_default().push(entry);
        }
    }
    let name_key = |entry: &&TreeEntry| (entry.name().to_lowercase(), entry.name().to_owned());
    folders.sort_by_cached_key(name_key);
    if filter == FileFilter::All {
        files.sort_by_cached_key(name_key);
    } else {
        files.sort_by_cached_key(|entry| (entry.path.to_lowercase(), entry.path.clone()));
    }
    let folders = folders
        .into_iter()
        .map(|entry| {
            let mut child_entries = children.remove(entry.path.as_str()).unwrap_or_default();
            child_entries.sort_by_cached_key(|entry| (!entry.is_folder(), name_key(entry)));
            FolderPreview {
                entry,
                sample: child_entries
                    .into_iter()
                    .take(2)
                    .map(TreeEntry::name)
                    .collect(),
            }
        })
        .collect();
    let counts = FileFilter::ALL
        .into_iter()
        .zip(totals)
        .filter(|(kind, count)| *kind == FileFilter::All || *count > 0)
        .collect();
    FolderContents {
        folders,
        files,
        counts,
    }
}

/// The second line of a tree row: kind plus what is known about it.
pub fn entry_detail(entry: &TreeEntry) -> String {
    if entry.is_folder() {
        return match entry.child_count {
            Some(1) => "1 item".to_owned(),
            Some(n) => format!("{n} items"),
            None => "Folder".to_owned(),
        };
    }
    match entry.size {
        Some(size) if !entry.kind.holds_frames() => {
            format!("{}, {}", entry.kind.label(), human_size(size))
        }
        _ => entry.kind.label().to_owned(),
    }
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.1} GB", b / (KB * KB * KB))
    }
}

/// "5m", "1h", "yesterday", "3d": how long ago an RFC 3339 time was.
pub fn ago(rfc3339: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(rfc3339) else {
        return String::new();
    };
    let secs = (now - at.with_timezone(&chrono::Utc)).num_seconds().max(0);
    match secs {
        0..60 => "now".to_owned(),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        86_400..172_800 => "yesterday".to_owned(),
        _ => format!("{}d", secs / 86_400),
    }
}

/// The right side of a tree row: who changed it last and when.
#[cfg(test)]
pub fn entry_meta(entry: &TreeEntry, now: chrono::DateTime<chrono::Utc>) -> String {
    let when = entry
        .modified_at
        .as_deref()
        .map(|t| ago(t, now))
        .unwrap_or_default();
    match (entry.last_editor.as_deref(), when.is_empty()) {
        (Some(who), false) => format!("{who}, {when}"),
        (Some(who), true) => who.to_owned(),
        (None, false) => when,
        (None, true) => String::new(),
    }
}

/// What a bot in the Space is doing, as the "Who is here" line says it.
pub fn presence_line(p: &SpacePresence) -> String {
    match (&p.path, &p.conversation_title) {
        (Some(path), _) => format!("in {}", file_name(path)),
        (None, Some(title)) if !title.is_empty() => format!("in chat “{title}”"),
        _ => "in a chat".to_owned(),
    }
}

/// One read a page makes, with its answer or its error.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Load<T, E = String> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(E),
}

impl<T, E> Load<T, E> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    FolderMissing,
    Other(String),
}

/// Sync health of a desktop-owned local Space against the active server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SyncStatus {
    #[default]
    Idle,
    Syncing,
    Synced,
    NeedsRelink {
        reason: String,
    },
    Error {
        message: String,
    },
}

/// What the Spaces section holds while the app runs: the Spaces, the open one, and each read
/// Space's tree and presence.
#[derive(Debug, Clone, Default)]
pub struct SpacesData {
    pub list: Vec<FolderSpace>,
    /// The list has been read once, so an empty list means none were added.
    pub loaded: bool,
    pub list_error: Option<String>,
    pub trees: std::collections::HashMap<String, Load<SpaceTree, TreeError>>,
    pub presence: std::collections::HashMap<String, Vec<SpacePresence>>,
    /// The last failed action on the Space screen (create, import, move, delete).
    pub action_error: Option<String>,
    /// Background sync health for the active local Space.
    pub sync_status: SyncStatus,
}

/// Search results borrow the registered Spaces and their cached tree entries.
#[derive(Debug, Default)]
pub struct SpaceSearchResults<'a> {
    pub spaces: Vec<&'a FolderSpace>,
    pub files: Vec<(&'a FolderSpace, &'a TreeEntry)>,
    /// Number of matching files before the display limit.
    pub file_count: usize,
    /// Some registered content may not have been searched.
    pub partial: bool,
}

impl SpacesData {
    /// Search only the currently cached trees, without initiating any reads.
    pub fn search(&self, query: &str, limit: usize) -> SpaceSearchResults<'_> {
        let mut result = SpaceSearchResults {
            partial: !self.loaded || self.list_error.is_some() || self.list.iter().any(|space| {
                !matches!(self.trees.get(&space.id), Some(Load::Ready(tree)) if !tree.truncated)
            }),
            ..Default::default()
        };
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return result;
        }
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut matches = Vec::new();
        for space in &self.list {
            let name = space.name.to_lowercase();
            let root = if space.is_personal() || space.managed {
                String::new()
            } else {
                space.path.to_lowercase()
            };
            if terms
                .iter()
                .all(|term| name.contains(term) || root.contains(term))
            {
                result.spaces.push(space);
            }
            let Some(tree) = self.trees.get(&space.id).and_then(Load::ready) else {
                continue;
            };
            let mut full_path = format!("{}/", root.trim_end_matches('/'));
            let root_len = full_path.len();
            for entry in &tree.entries {
                if entry.path.is_empty() || (!space.is_personal() && entry.is_folder()) {
                    continue;
                }
                let relative = entry.path.as_str();
                full_path.truncate(root_len);
                full_path.push_str(&relative.to_lowercase());
                let editor = entry.last_editor.as_deref().unwrap_or("").to_lowercase();
                if !terms.iter().all(|term| {
                    full_path.contains(term) || name.contains(term) || editor.contains(term)
                }) {
                    continue;
                }
                let path = &full_path[root_len..];
                let filename = file_name(path);
                let rank = if filename == query || path == query || full_path == query {
                    0
                } else if filename.starts_with(&query) {
                    1
                } else if terms.iter().all(|term| filename.contains(term)) {
                    2
                } else {
                    3
                };
                matches.push((rank, space, entry));
            }
        }
        result.spaces.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        result.file_count = matches.len();
        let order = |a: &(u8, &FolderSpace, &TreeEntry), b: &(u8, &FolderSpace, &TreeEntry)| {
            a.0.cmp(&b.0)
                .then_with(|| b.2.modified_at.cmp(&a.2.modified_at))
                .then_with(|| a.1.id.cmp(&b.1.id))
                .then_with(|| a.2.path.cmp(&b.2.path))
        };
        if matches.len() > limit {
            matches.select_nth_unstable_by(limit, order);
            matches.truncate(limit);
        }
        matches.sort_unstable_by(order);
        result.files = matches
            .into_iter()
            .map(|(_, space, entry)| (space, entry))
            .collect();
        result
    }

    pub fn tree_folder_missing(&self, id: &str) -> bool {
        matches!(
            self.trees.get(id),
            Some(Load::Failed(TreeError::FolderMissing))
        )
    }

    pub fn current_folder(&self) -> Option<&FolderSpace> {
        self.list.iter().find(|space| space.is_personal())
    }

    pub fn space(&self, id: &str) -> Option<&FolderSpace> {
        self.list.iter().find(|s| s.id == id)
    }

    fn entries(&self) -> impl Iterator<Item = (&FolderSpace, &TreeEntry)> {
        self.list
            .iter()
            .filter_map(|space| Some((space, self.trees.get(&space.id)?.ready()?)))
            .flat_map(|(space, tree)| tree.entries.iter().map(move |entry| (space, entry)))
    }

    /// Entries across every read Space, most recently changed first: what @ offers first.
    pub fn recent_files(&self) -> Vec<(FolderSpace, TreeEntry)> {
        let mut files: Vec<_> = self
            .entries()
            .map(|(space, entry)| (space.clone(), entry.clone()))
            .collect();
        files.sort_by(|a, b| b.1.modified_at.cmp(&a.1.modified_at));
        files
    }
}

/// What a link clicked in a message does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageLink {
    /// `rushdino://space/<spaceId>/<url-encoded path>`: opens that file's window.
    SpaceFile { space_id: String, path: String },
    /// A valid local `file:///` (or `file://localhost/`) path on this computer.
    LocalFile(std::path::PathBuf),
    /// An `http(s)` link: the system browser opens it.
    External,
    /// Anything else does nothing.
    Ignored,
}

/// Classifies a link clicked in a message.
pub fn message_link(href: &str) -> MessageLink {
    if let Some(rest) = href.strip_prefix("rushdino://space/")
        && let Some((space_id, path)) = rest.split_once('/')
        && !space_id.is_empty()
        && let Some(path) = percent_decode(path)
        && space_relative_path(&path)
    {
        return MessageLink::SpaceFile {
            space_id: space_id.to_owned(),
            path,
        };
    }
    if let Some(path) = parse_local_file_uri(href) {
        return MessageLink::LocalFile(path);
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        MessageLink::External
    } else {
        MessageLink::Ignored
    }
}

/// Parses a local `file:///` or `file://localhost/` URI into a path, rejecting remote hosts,
/// control characters, parent traversal (`..`), and system directories.
fn parse_local_file_uri(href: &str) -> Option<std::path::PathBuf> {
    let raw_path = href
        .strip_prefix("file:///")
        .or_else(|| href.strip_prefix("file://localhost/"))?;
    let decoded = percent_decode(raw_path)?;
    if decoded.is_empty() || decoded.chars().any(char::is_control) {
        return None;
    }
    #[cfg(unix)]
    let path = {
        let candidate = std::path::PathBuf::from(format!("/{decoded}"));
        if candidate
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        const BLOCKED_PREFIXES: &[&str] = &[
            "/etc",
            "/private/etc",
            "/System",
            "/usr",
            "/bin",
            "/sbin",
            "/dev",
            "/proc",
            "/sys",
        ];
        if BLOCKED_PREFIXES
            .iter()
            .any(|prefix| candidate.starts_with(prefix))
        {
            return None;
        }
        if candidate == std::path::Path::new("/") {
            return None;
        }
        candidate
    };
    #[cfg(windows)]
    let path = {
        let bytes = decoded.as_bytes();
        if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
            return None;
        }
        let candidate = std::path::PathBuf::from(&decoded);
        if candidate
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        candidate
    };
    Some(path)
}

/// Explicit allowlist of non-executable media and document extensions safe to open with the
/// system's default viewer. Everything else (apps, scripts, installers, HTML, directories) is
/// only revealed in the file manager.
pub fn is_safe_openable_local_file(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "mov"
            | "m4v"
            | "mkv"
            | "webm"
            | "avi"
            | "mp3"
            | "wav"
            | "m4a"
            | "aac"
            | "flac"
            | "ogg"
            | "aiff"
            | "aif"
            | "mid"
            | "midi"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "bmp"
            | "tiff"
            | "heic"
            | "svg"
            | "pdf"
            | "md"
            | "markdown"
            | "txt"
            | "csv"
            | "tsv"
            | "rtf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "srt"
            | "vtt"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "log"
    )
}

/// A path a Space link may name: relative to the Space folder and staying inside it. A bot
/// writes these links, so an absolute path (`/Applications/X.app`, `C:\…`, `\\host`), a
/// `..` step, an empty or `.` step, a backslash or a control character is refused.
pub fn space_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Maps My Space aliases (`personal`, `my-space`, `my_space`, `default`) to
/// `FolderSpace::PERSONAL_ID`; returns all other Space IDs unchanged.
pub fn canonical_space_id(space_id: &str) -> &str {
    if space_id == FolderSpace::PERSONAL_ID
        || matches!(
            space_id.to_ascii_lowercase().as_str(),
            "personal" | "my-space" | "my_space" | "default"
        )
    {
        FolderSpace::PERSONAL_ID
    } else {
        space_id
    }
}

/// The link a file's chip in a message points at.
pub fn space_file_link(space_id: &str, path: &str) -> String {
    let encoded: String = path
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("rushdino://space/{space_id}/{encoded}")
}

/// A sent message as its bubble shows it: each Space file tag the chat box wrote as
/// `[label](rushdino://space/...)` reads `@label` again.
pub fn tags_as_text(content: &str) -> std::borrow::Cow<'_, str> {
    if !content.contains("](rushdino://space/") {
        return std::borrow::Cow::Borrowed(content);
    }
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let tag = after.find("](rushdino://space/").and_then(|close| {
            let label = &after[..close];
            let link = &after[close + 2..];
            let end = link.find(')')?;
            let well_formed =
                !label.contains(['[', ']', '\n']) && !link[..end].contains(char::is_whitespace);
            well_formed.then_some((label, close + 2 + end + 1))
        });
        match tag {
            Some((label, len)) => {
                out.push_str(&rest[..open]);
                out.push('@');
                out.push_str(label);
                rest = &after[len..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Decodes `%XX` escapes; `None` when one is malformed or the result is not UTF-8.
pub(crate) fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
