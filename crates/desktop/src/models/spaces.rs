//! Folder Spaces (`/api/spaces/*`): a Space is a real folder on disk holding files of many
//! kinds. Its screen lists the folder tree, the results bots saved there and who is present;
//! each file opens its own window with a team chat.

use serde::{Deserialize, Serialize};

use super::board::BotTask;

/// A folder the user added as a Space.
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
        self.managed && self.id == Self::PERSONAL_ID
    }
}

/// What kind of entry a tree path holds, which decides its icon and how it opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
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
    #[default]
    #[serde(other)]
    Other,
}

impl FileKind {
    /// A file's kind by its extension, for a path the tree has not listed yet.
    pub fn from_name(path: &str) -> Self {
        let name = file_name(path);
        let Some((_, ext)) = name.rsplit_once('.') else {
            return Self::Other;
        };
        match ext.to_ascii_lowercase().as_str() {
            "canvas" => Self::Canvas,
            "song" => Self::Song,
            "rdvideo" => Self::Video,
            "mov" | "mp4" | "m4v" | "webm" => Self::Footage,
            "md" | "markdown" | "mdx" => Self::Doc,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "swift" | "go" | "c" | "h" | "cpp"
            | "java" | "kt" | "rb" | "sh" | "css" | "html" | "json" | "toml" | "yaml" | "yml"
            | "sql" => Self::Code,
            "txt" | "csv" | "log" | "bib" => Self::Text,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Self::Image,
            "wav" | "mp3" | "m4a" | "flac" | "aiff" => Self::Audio,
            "pdf" => Self::Pdf,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Canvas => "Canvas",
            Self::Song => "Song",
            Self::Video => "Video",
            Self::Doc => "Doc",
            Self::Code => "Code",
            Self::Text => "Text",
            Self::Image => "Image",
            Self::Pdf => "PDF",
            Self::Audio => "Audio",
            Self::Footage => "Video source",
            Self::Other => "File",
        }
    }

    /// Kinds a file window edits in place (the rest open in their own app).
    pub fn opens_in_window(self) -> bool {
        matches!(
            self,
            Self::Canvas | Self::Song | Self::Video | Self::Doc | Self::Code | Self::Text
        )
    }

    /// The filter tab a kind falls under on the Space screen.
    pub fn filter(self) -> FileFilter {
        match self {
            Self::Canvas => FileFilter::Canvas,
            Self::Song => FileFilter::Songs,
            Self::Doc | Self::Text | Self::Pdf => FileFilter::Docs,
            Self::Code => FileFilter::Code,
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
    Song,
    Video,
    Doc,
}

impl NewFileKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::SvgFrame => "Frame",
            Self::File => "File",
            Self::Canvas => "Canvas",
            Self::Song => "Song",
            Self::Video => "Video",
            Self::Doc => "Doc",
        }
    }

    /// The name a new file starts with, before the user renames it.
    pub fn default_name(self) -> &'static str {
        match self {
            Self::SvgFrame => "Frame.svg",
            Self::File => "Untitled.txt",
            Self::Canvas => "Untitled.canvas",
            Self::Song => "Untitled.song",
            Self::Video => "Untitled.rdvideo",
            Self::Doc => "Untitled.md",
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
    Code,
    Media,
    Other,
}

impl FileFilter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Docs,
        Self::Code,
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
            Self::Code => "Code",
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
                    "render" => "Rendering",
                    "create" => "Creating",
                    _ => "Checking",
                },
                file_name(&self.path)
            )
        } else {
            format!("Waiting for {} · {}", self.device, file_name(&self.path))
        }
    }
}

/// One path in a Space's tree. A `*.canvas` bundle folder is one entry of kind canvas.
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceTree {
    #[serde(default)]
    pub space: Option<FolderSpace>,
    #[serde(default)]
    pub entries: Vec<TreeEntry>,
    #[serde(default)]
    pub truncated: bool,
}

/// Something a bot made and saved into the Space: a report, a doc, an artifact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceResult {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// Immutable delivered bytes, when the result was published with a snapshot.
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub manifest: Option<Vec<ResultFile>>,
    #[serde(default)]
    pub kind: FileKind,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub bot_name: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub conversation_title: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultFile {
    pub path: String,
    pub source_id: String,
}

/// An OKF page indexed from a Space. The revision identifies the indexed bytes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgePage {
    #[serde(skip)]
    pub release: Option<String>,
    pub space_id: String,
    pub path: String,
    pub title: String,
    #[serde(rename = "type", default)]
    pub page_type: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub snippet: String,
    pub revision: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub reviewed_at: Option<String>,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub superseded_by: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseHistory {
    pub active: Option<String>,
    pub items: Vec<KnowledgeRelease>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeRelease {
    pub id: String,
    pub created_at: String,
    pub pages: std::collections::BTreeMap<String, String>,
    pub changes: ReleaseChanges,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseChanges {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgePromotion {
    pub id: String,
    pub space_id: String,
    pub text: String,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub evidence: Vec<KnowledgeEvidence>,
    /// The Knowledge page an applied proposal wrote.
    #[serde(default)]
    pub page_id: Option<String>,
}

/// Where a Space's Knowledge page stands in the team catalogue, the pages bots outside the
/// Space can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareState {
    NotShared,
    /// The catalogue holds the revision the list shows.
    Shared,
    /// The catalogue holds an earlier revision of the page.
    SharedEarlier,
}

impl ShareState {
    /// The tag on the page's row, if any.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::NotShared => None,
            Self::Shared => Some("Shared"),
            Self::SharedEarlier => Some("Shared (earlier version)"),
        }
    }
}

/// How `page` stands in the shared catalogue `shared`.
pub fn share_state(shared: &[KnowledgePage], page: &KnowledgePage) -> ShareState {
    match shared
        .iter()
        .find(|item| item.space_id == page.space_id && item.path == page.path)
    {
        None => ShareState::NotShared,
        Some(item) if item.revision == page.revision => ShareState::Shared,
        Some(_) => ShareState::SharedEarlier,
    }
}

/// A new Knowledge page typed as `name` in folder `parent`: its title, and its Markdown path
/// named after the title.
pub fn knowledge_page_path(parent: &str, name: &str) -> (String, String) {
    let name = name.trim();
    let title = name.strip_suffix(".md").unwrap_or(name).trim().to_owned();
    let file = format!("{}.md", title.replace(['/', '\\'], "-"));
    (title, join_path(parent, &file))
}

/// The Markdown files of a tree as they stand (path, time, size): when this changes, the
/// Space's Knowledge pages may have new revisions.
pub fn markdown_signature(tree: &SpaceTree) -> Vec<(&str, Option<&str>, Option<u64>)> {
    tree.entries
        .iter()
        .filter(|entry| entry.path.to_ascii_lowercase().ends_with(".md"))
        .map(|entry| {
            (
                entry.path.as_str(),
                entry.modified_at.as_deref(),
                entry.size,
            )
        })
        .collect()
}

/// Dreaming's proposals for one Space that wait for the operator to promote or reject them.
pub fn pending_promotions<'a>(
    items: &'a [KnowledgePromotion],
    space_id: &str,
) -> Vec<&'a KnowledgePromotion> {
    items
        .iter()
        .filter(|item| item.space_id == space_id && item.status == "pending")
        .collect()
}

/// The applied proposal that wrote the Knowledge page at `path`, which the operator can undo.
pub fn applied_promotion<'a>(
    items: &'a [KnowledgePromotion],
    space_id: &str,
    path: &str,
) -> Option<&'a KnowledgePromotion> {
    items.iter().find(|item| {
        item.space_id == space_id
            && item.status == "applied"
            && item.page_id.as_deref() == Some(path)
    })
}

/// The reasons offered for rejecting or undoing a proposal: what the server stores, and the
/// words after the action in its menu.
pub const PROMOTION_REASONS: [(&str, &str); 3] = [
    ("Wrong", "it is wrong"),
    ("Unclear", "it is unclear"),
    ("Not now", "not now"),
];

/// Who a proposal's evidence came from, for the line under it.
pub fn evidence_source(provenance: &str) -> &'static str {
    match provenance {
        "user" => "You said",
        "agent" => "A bot said",
        "third_party" => "From the web",
        _ => "System",
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct KnowledgeEvidence {
    pub content: String,
    pub provenance: String,
}

/// A bot working in the Space now: in a chat, or in one of its files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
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

/// A file opened in its own window: its shared conversation and mission.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceFile {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub kind: FileKind,
    pub conversation_id: String,
    #[serde(default)]
    pub mission_id: String,
}

/// A post one bot sent another in a file's team thread ("Dino → Designer · request"). The
/// server sends the agent message store's rows as they are, in snake_case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TeamPost {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
}

/// A field the server may send as `null`, read as its default.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRun {
    pub id: String,
    #[serde(default)]
    pub state: String,
}

/// `files/open` and `files/detail`: the file with its team thread.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDetail {
    #[serde(default)]
    pub pending_check: Option<PendingCheck>,
    pub file: SpaceFile,
    #[serde(default)]
    pub tasks: Vec<BotTask>,
    #[serde(default)]
    pub team_messages: Vec<TeamPost>,
    #[serde(default)]
    pub active_run: Option<ActiveRun>,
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
    #[serde(default)]
    pub knowledge_revision: Option<String>,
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
pub struct AddSpaceRequest {
    /// The folder to link; with `git_url`, the folder the clone goes into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_url: Option<String>,
}

/// One folder of the server's disk, in the picker that adds a Space on a server elsewhere.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerFolder {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub is_git_repo: bool,
    #[serde(default)]
    pub selectable: bool,
}

/// A folder of the server's disk and the folders in it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerFolders {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub home_path: Option<String>,
    #[serde(default)]
    pub can_select_current: bool,
    #[serde(default)]
    pub entries: Vec<ServerFolder>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFolderRequest {
    pub parent_path: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFileRequest {
    pub parent_path: String,
    pub name: String,
    pub kind: NewFileKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportFilesRequest {
    pub parent_path: String,
    /// Absolute local paths, copied into the Space.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteFileRequest {
    pub path: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_modified_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMessageRequest {
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
}

/// The last segment of a `/`-separated path.
pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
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

/// A folder name the user typed is usable: not empty, no path separators, not `.`/`..`.
pub fn valid_entry_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', '\0'])
        && !name.eq_ignore_ascii_case(".git")
        && !name.eq_ignore_ascii_case(".rushdino")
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
        Some(size) if !matches!(entry.kind, FileKind::Canvas) => {
            format!("{} · {}", entry.kind.label(), human_size(size))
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
pub fn entry_meta(entry: &TreeEntry, now: chrono::DateTime<chrono::Utc>) -> String {
    let when = entry
        .modified_at
        .as_deref()
        .map(|t| ago(t, now))
        .unwrap_or_default();
    match (entry.last_editor.as_deref(), when.is_empty()) {
        (Some(who), false) => format!("{who} · {when}"),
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

/// The team the file window's header shows: bots with a post, a task or a live presence there.
pub fn file_team(detail: &FileDetail) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let mut push = |id: &str| {
        if !id.is_empty() && id != "user" && !ids.iter().any(|x| x == id) {
            ids.push(id.to_owned());
        }
    };
    for post in &detail.team_messages {
        push(&post.from_agent);
        push(&post.to_agent);
    }
    for task in &detail.tasks {
        if let Some(agent) = &task.assigned_agent {
            push(agent);
        }
    }
    ids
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

    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    FolderMissing,
    Other(String),
}

/// What the Spaces section holds while the app runs: the Spaces, the open one, and each read
/// Space's tree, results and presence.
#[derive(Debug, Clone, Default)]
pub struct SpacesData {
    pub list: Vec<FolderSpace>,
    /// The list has been read once, so an empty list means none were added.
    pub loaded: bool,
    pub list_error: Option<String>,
    /// The selected folder. Without a selection, Spaces opens its overview.
    pub selected: Option<String>,
    pub trees: std::collections::HashMap<String, Load<SpaceTree, TreeError>>,
    pub results: std::collections::HashMap<String, Load<Vec<SpaceResult>>>,
    pub knowledge: std::collections::HashMap<String, Load<Vec<KnowledgePage>>>,
    pub shared_knowledge: Load<Vec<KnowledgePage>>,
    pub releases: std::collections::HashMap<String, Load<ReleaseHistory>>,
    pub knowledge_promotions: Load<Vec<KnowledgePromotion>>,
    pub presence: std::collections::HashMap<String, Vec<SpacePresence>>,
    /// The last failed action on the Space screen (create, import, move, delete).
    pub action_error: Option<String>,
    pub action_notice: Option<String>,
    /// Uploads of local files still going to a server on another machine.
    pub sending: usize,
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
            let root = if space.managed {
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
            for entry in tree.entries.iter().filter(|entry| !entry.is_folder()) {
                full_path.truncate(root_len);
                full_path.push_str(&entry.path.to_lowercase());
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

    /// Never redirect a write intended for a missing selected folder to My Space.
    pub fn current_folder(&self) -> Option<&FolderSpace> {
        match self.selected.as_ref() {
            Some(_) => self.selected_space(),
            None => self.list.iter().find(|space| space.is_personal()),
        }
    }

    pub fn selected_space(&self) -> Option<&FolderSpace> {
        self.space(self.selected.as_deref()?)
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

    /// A short list for the overview. Only files with known modification times qualify.
    pub fn latest_files(&self, limit: usize) -> Vec<(&FolderSpace, &TreeEntry)> {
        let mut files: Vec<_> = self
            .entries()
            .filter(|(_, entry)| !entry.is_folder() && entry.modified_at.is_some())
            .collect();
        let newest_first = |a: &(&FolderSpace, &TreeEntry), b: &(&FolderSpace, &TreeEntry)| {
            b.1.modified_at
                .cmp(&a.1.modified_at)
                .then_with(|| a.0.id.cmp(&b.0.id))
                .then_with(|| a.1.path.cmp(&b.1.path))
        };
        if files.len() > limit {
            files.select_nth_unstable_by(limit, newest_first);
            files.truncate(limit);
        }
        files.sort_unstable_by(newest_first);
        files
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
    if href.starts_with("http://") || href.starts_with("https://") {
        MessageLink::External
    } else {
        MessageLink::Ignored
    }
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
