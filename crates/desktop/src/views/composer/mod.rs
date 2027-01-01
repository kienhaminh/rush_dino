//! The chat box every bot chat, group and file page uses.
//!
//! One shape in every state: a rounded box with the text on top (it grows to `MAX_LINES`, then
//! scrolls) and a toolbar below, so nothing moves when a message wraps or a file is attached.
//! Attachments sit above the text. The toolbar's left holds Attach and @, which types `@` like
//! the keyboard does and opens the picker of files, folders, Spaces (and, in a group, members)
//! right above the box. Its right holds the mic and Send, which stays in place: tonal while
//! there is nothing to send, indigo once there is. While the team works and the box is empty,
//! Stop takes Send's place. Dictation keeps the same box: its wave and timer take the toolbar.

mod clipboard;
mod dictation;
pub mod mention;
mod skill_picker;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    Window, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex,
    input::{
        Enter, Escape, InlineToken, InputContent, InputEvent, InputToken, MoveDown, MoveUp,
        Textarea, TextareaState,
    },
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::cache::composer::{ComposerDraft, ComposerDraftStore, ComposerToken};
use crate::models::brain::{BrainLoad, SkillRecord};
use crate::models::spaces::FileKind;
use crate::runtime::dictation::{
    DictationDraftAnchor, DictationPhase, DictationWsSession, bridge::WebRtcBridge,
};
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, DISABLED_OPACITY, EmbeddedField, RADIUS_LG, RADIUS_PILL, RADIUS_SHEET,
    RushTheme, SmoothDiv, SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    floating_surface,
};
use mention::{
    MentionItem, MentionList, item_place, mention_items, mention_query, token_reference, walk_query,
};
use skill_picker::{MAX_SELECTED_SKILLS, matching_skills, skill_query};

/// Every button in the toolbar (attach, @, mic, send, stop): one round size.
const ROUND: f32 = 28.0;
/// Rows of text before the box scrolls.
const MAX_LINES: usize = 8;

pub(crate) enum DictationSession {
    Realtime(DictationWsSession),
    Record,
}

pub(crate) struct ActiveDictation {
    anchor: DictationDraftAnchor,
    bridge: WebRtcBridge,
    session: DictationSession,
}

/// Semantic file category used for composer previews, drop overlays, and sent cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachmentCategory {
    Image,
    Pdf,
    Document,
    Spreadsheet,
    Data,
    Code,
    Audio,
    Video,
    Archive,
    Folder,
    File,
}

fn normalized_extension(name: &str) -> Option<String> {
    let trimmed = name.trim();
    let trimmed = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let file_part = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let (_, ext) = file_part.rsplit_once('.')?;
    let lower = ext.to_ascii_lowercase();
    (!lower.is_empty()).then_some(lower)
}

pub(crate) fn attachment_category(name: &str, is_dir: bool) -> AttachmentCategory {
    if is_dir {
        return AttachmentCategory::Folder;
    }
    let Some(ext) = normalized_extension(name) else {
        return AttachmentCategory::File;
    };
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "heif"
        | "tiff" | "tif" | "avif" => AttachmentCategory::Image,
        "pdf" => AttachmentCategory::Pdf,
        "doc" | "docx" | "rtf" | "odt" | "pages" | "md" | "markdown" | "mdx" | "txt" | "tex"
        | "rst" | "adoc" | "log" => AttachmentCategory::Document,
        "csv" | "tsv" | "xls" | "xlsx" | "xlsm" | "ods" | "numbers" => {
            AttachmentCategory::Spreadsheet
        }
        "json" | "jsonl" | "json5" | "yaml" | "yml" | "toml" | "xml" | "sql" | "graphql"
        | "gql" | "proto" | "env" | "ini" | "cfg" | "conf" | "bib" => AttachmentCategory::Data,
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "swift" | "go" | "c" | "h"
        | "cpp" | "hpp" | "cc" | "java" | "kt" | "kts" | "rb" | "php" | "sh" | "bash" | "zsh"
        | "fish" | "ps1" | "css" | "scss" | "sass" | "less" | "html" | "htm" | "vue" | "svelte"
        | "astro" | "dart" | "lua" | "zig" | "r" | "ex" | "exs" | "erl" | "hs" | "scala" | "pl"
        | "cs" | "fs" => AttachmentCategory::Code,
        "mp3" | "wav" | "m4a" | "flac" | "ogg" | "opus" | "aac" | "aiff" | "aif" | "wma"
        | "mid" | "midi" => AttachmentCategory::Audio,
        "mp4" | "mov" | "m4v" | "webm" | "mkv" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" => {
            AttachmentCategory::Video
        }
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst" => {
            AttachmentCategory::Archive
        }
        _ => AttachmentCategory::File,
    }
}

impl AttachmentCategory {
    pub(crate) fn icon(self) -> KitIcon {
        match self {
            Self::Image => KitIcon::Image,
            Self::Pdf | Self::Document => KitIcon::FileText,
            Self::Spreadsheet => KitIcon::FileSpreadsheet,
            Self::Data => KitIcon::FileBraces,
            Self::Code => KitIcon::FileCode,
            Self::Audio => KitIcon::FileMusic,
            Self::Video => KitIcon::FileVideoCamera,
            Self::Archive => KitIcon::FileArchive,
            Self::Folder => KitIcon::Folder,
            Self::File => KitIcon::File,
        }
    }

    pub(crate) fn colors(self, rush: RushTheme) -> (gpui::Hsla, gpui::Hsla) {
        match self {
            Self::Pdf => (rush.danger, rush.danger_surface),
            Self::Document | Self::Image | Self::Audio | Self::Video => {
                (rush.accent_text, rush.accent_surface)
            }
            Self::Spreadsheet => (rush.success, rush.success_surface),
            Self::Data | Self::Code => (rush.attention, rush.attention_surface),
            Self::Archive | Self::Folder | Self::File => (rush.icon, rush.sunken),
        }
    }

    fn short_fallback(self) -> &'static str {
        match self {
            Self::Image => "IMAGE",
            Self::Pdf => "PDF",
            Self::Document => "DOC",
            Self::Spreadsheet => "SHEET",
            Self::Data => "DATA",
            Self::Code => "CODE",
            Self::Audio => "AUDIO",
            Self::Video => "VIDEO",
            Self::Archive => "ARCHIVE",
            Self::Folder => "Folder",
            Self::File => "FILE",
        }
    }

    pub(crate) fn badge_label(self, name: &str) -> String {
        if self == Self::Folder {
            return "Folder".to_owned();
        }
        if let Some(ext) = normalized_extension(name)
            && ext.len() <= 5
        {
            return ext.to_ascii_uppercase();
        }
        self.short_fallback().to_owned()
    }

    pub(crate) fn kind_description(self, name: &str) -> String {
        match self {
            Self::Folder => "Folder".to_owned(),
            Self::Image => "Image".to_owned(),
            Self::Pdf => "PDF Document".to_owned(),
            Self::Document => match normalized_extension(name).as_deref() {
                Some("md" | "markdown" | "mdx") => "Markdown".to_owned(),
                Some("txt" | "log") => "Text Document".to_owned(),
                _ => "Document".to_owned(),
            },
            Self::Spreadsheet => "Spreadsheet".to_owned(),
            Self::Data => "Data File".to_owned(),
            Self::Code => "Source Code".to_owned(),
            Self::Audio => "Audio".to_owned(),
            Self::Video => "Video".to_owned(),
            Self::Archive => "Archive".to_owned(),
            Self::File => match normalized_extension(name) {
                Some(ext) if ext.len() <= 5 => format!("{} File", ext.to_ascii_uppercase()),
                _ => "File".to_owned(),
            },
        }
    }
}

pub(crate) fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Supported raster/vector extensions rendered with inline image previews.
pub(crate) fn is_image_attachment_path(path: &str) -> bool {
    attachment_category(path, false) == AttachmentCategory::Image
}

/// Overlay icon and copy for an external file drag.
pub(crate) fn drop_overlay_copy(paths: &[std::path::PathBuf]) -> (KitIcon, String) {
    let count = paths.len();
    if count == 0 {
        return (KitIcon::Upload, "Drop to attach".to_owned());
    }
    let first = attachment_category(&paths[0].to_string_lossy(), paths[0].is_dir());
    let uniform = paths
        .iter()
        .all(|p| attachment_category(&p.to_string_lossy(), p.is_dir()) == first);
    if uniform {
        let icon = if count > 1 && first == AttachmentCategory::Image {
            KitIcon::Images
        } else {
            first.icon()
        };
        let label = match (first, count) {
            (AttachmentCategory::Image, 1) => "Drop to attach image".to_owned(),
            (AttachmentCategory::Image, n) => format!("Drop to attach {n} images"),
            (AttachmentCategory::Folder, 1) => "Drop to attach folder".to_owned(),
            (AttachmentCategory::Folder, n) => format!("Drop to attach {n} folders"),
            (AttachmentCategory::Pdf, 1) => "Drop to attach PDF".to_owned(),
            (AttachmentCategory::Pdf, n) => format!("Drop to attach {n} PDFs"),
            (AttachmentCategory::Document, 1) => "Drop to attach document".to_owned(),
            (AttachmentCategory::Document, n) => format!("Drop to attach {n} documents"),
            (AttachmentCategory::Spreadsheet, 1) => "Drop to attach spreadsheet".to_owned(),
            (AttachmentCategory::Spreadsheet, n) => format!("Drop to attach {n} spreadsheets"),
            (AttachmentCategory::Data, 1) => "Drop to attach data file".to_owned(),
            (AttachmentCategory::Data, n) => format!("Drop to attach {n} data files"),
            (AttachmentCategory::Code, 1) => "Drop to attach code file".to_owned(),
            (AttachmentCategory::Code, n) => format!("Drop to attach {n} code files"),
            (AttachmentCategory::Audio, 1) => "Drop to attach audio".to_owned(),
            (AttachmentCategory::Audio, n) => format!("Drop to attach {n} audio files"),
            (AttachmentCategory::Video, 1) => "Drop to attach video".to_owned(),
            (AttachmentCategory::Video, n) => format!("Drop to attach {n} videos"),
            (AttachmentCategory::Archive, 1) => "Drop to attach archive".to_owned(),
            (AttachmentCategory::Archive, n) => format!("Drop to attach {n} archives"),
            (AttachmentCategory::File, 1) => "Drop to attach 1 file".to_owned(),
            (AttachmentCategory::File, n) => format!("Drop to attach {n} files"),
        };
        return (icon, label);
    }
    let label = match count {
        1 => "Drop to attach 1 file".to_owned(),
        n => format!("Drop to attach {n} files"),
    };
    (KitIcon::Files, label)
}

/// A local file or folder attached with + or by dropping it on the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
}

impl Attachment {
    pub fn from_path(path: &std::path::Path) -> Self {
        let meta = std::fs::metadata(path).ok();
        let is_dir = meta.as_ref().map_or_else(|| path.is_dir(), |m| m.is_dir());
        let size_bytes = if is_dir { None } else { meta.map(|m| m.len()) };
        Self {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().map_or_else(
                || path.to_string_lossy().into_owned(),
                |n| n.to_string_lossy().into_owned(),
            ),
            is_dir,
            size_bytes,
        }
    }

    pub(crate) fn category(&self) -> AttachmentCategory {
        attachment_category(&self.name, self.is_dir)
    }

    pub fn is_image(&self) -> bool {
        self.category() == AttachmentCategory::Image
    }

    pub(crate) fn subtitle(&self) -> String {
        let badge = self.category().badge_label(&self.name);
        match self.size_bytes {
            Some(bytes) => format!("{badge}, {}", format_file_size(bytes)),
            None => badge,
        }
    }
}

/// What a send carries: the text with each tag written as a Space file link, and the
/// attached local files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerMessage {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub skill_names: Vec<String>,
    pub request_id: String,
    pub draft: Option<(String, Arc<ComposerDraft>)>,
}

impl ComposerMessage {
    /// The message as one text: attachments listed after it by their local paths.
    pub fn into_text(self) -> String {
        let paths: Vec<String> = self.attachments.into_iter().map(|a| a.path).collect();
        attached_text(&self.text, &paths)
    }

    /// The attached files' local paths, to send to a server on another machine.
    pub fn attachment_paths(&self) -> Vec<std::path::PathBuf> {
        self.attachments
            .iter()
            .map(|a| std::path::PathBuf::from(&a.path))
            .collect()
    }
}

/// `text` with the attached files listed after it by `paths`.
pub fn attached_text(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    let list: Vec<String> = paths.iter().map(|path| format!("- {path}")).collect();
    format!("{text}\n\nAttached:\n{}", list.join("\n"))
}

/// What the user has picked in the open file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    /// Its name, as the chat box shows it.
    pub label: String,
    /// Where the bots find it, when its name alone does not say.
    pub place: Option<String>,
}

impl From<String> for Picked {
    fn from(label: String) -> Self {
        Self { label, place: None }
    }
}

/// `text` with what the user has picked in the file, so "this" in it has a meaning.
pub fn selected_text(text: &str, selection: Option<&Picked>) -> String {
    match selection {
        Some(Picked {
            label,
            place: Some(place),
        }) => format!("{text}\n\nSelected in the file: {label} ({place})"),
        Some(Picked { label, .. }) => format!("{text}\n\nSelected in the file: {label}"),
        None => text.to_owned(),
    }
}

/// Source references occupy their own lines so the server can associate them with a turn.
pub fn attached_source_text(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    format!("{text}\n\nAttached:\n{}", paths.join("\n"))
}

pub enum ComposerEvent {
    Send(ComposerMessage),
    Stop,
    /// The message goes without what is picked in the file.
    DropSelection,
}

/// The @ picker while it is open: the list and which row Enter picks.
struct Mention {
    at: usize,
    list: MentionList,
    highlighted: usize,
}

/// The `/` skill picker while it is open on the Main chat composer.
struct SkillPicker {
    slash: usize,
    items: Vec<SkillRecord>,
    highlighted: usize,
}

const DRAFT_SAVE_ERROR: &str = "Could not save this draft. Check storage and try again.";

#[derive(Default)]
struct DraftState {
    drafts: HashMap<String, ComposerDraft>,
    pending: HashMap<String, Vec<(String, PathBuf, Option<PathBuf>)>>,
    ordered: HashMap<String, Vec<Attachment>>,
    errors: HashMap<String, String>,
    dirty_scopes: HashMap<String, u64>,
    next_revision: u64,
    writer_active: bool,
    save_errors: HashMap<String, String>,
}

/// Persists one dirty scope while holding `io_lock` strictly outside `state`.
/// Callers must always acquire `io_lock` before `state` to prevent deadlocks.
fn save_one_dirty_draft(
    state: &Mutex<DraftState>,
    io_lock: &Mutex<()>,
) -> Option<(String, anyhow::Result<()>)> {
    let _io = io_lock.lock().unwrap_or_else(|e| e.into_inner());
    let (scope, rev, draft) = {
        let locked = state.lock().unwrap_or_else(|e| e.into_inner());
        let (scope, &rev) = locked.dirty_scopes.iter().next()?;
        let scope = scope.clone();
        let draft = locked
            .drafts
            .get(&scope)
            .cloned()
            .unwrap_or_else(Composer::empty_draft);
        (scope, rev, draft)
    };
    let result = ComposerDraftStore::default().save(&scope, &draft);
    {
        let mut locked = state.lock().unwrap_or_else(|e| e.into_inner());
        if locked.dirty_scopes.get(&scope) == Some(&rev) {
            locked.dirty_scopes.remove(&scope);
        }
        match &result {
            Ok(()) => {
                locked.save_errors.remove(&scope);
            }
            Err(err) => {
                log::error!("Could not save composer draft: {err:#}");
                locked
                    .save_errors
                    .insert(scope.clone(), DRAFT_SAVE_ERROR.to_owned());
            }
        }
    }
    Some((scope, result))
}

fn flush_pending_drafts(state: &Mutex<DraftState>, io_lock: &Mutex<()>) {
    while save_one_dirty_draft(state, io_lock).is_some() {}
}

type PendingFiles = Vec<(String, PathBuf, Option<PathBuf>)>;

fn durable_paths(attachments: &[Attachment], pending: &PendingFiles) -> Vec<PathBuf> {
    attachments
        .iter()
        .map(|a| PathBuf::from(&a.path))
        .filter_map(
            |path| match pending.iter().find(|(_, original, _)| original == &path) {
                Some((_, _, snapshot)) => snapshot.clone(),
                None => Some(path),
            },
        )
        .collect()
}

/// The text the send action produces, reconstructed from a persisted draft.
fn draft_payload_text(draft: &ComposerDraft) -> Option<String> {
    let mut result = String::new();
    let mut offset = 0;
    for token in &draft.tokens {
        result.push_str(draft.text.get(offset..token.start)?);
        draft.text.get(token.start..token.end)?;
        result.push_str(&token_reference(&token.id, &token.text));
        offset = token.end;
    }
    result.push_str(draft.text.get(offset..)?);
    Some(result.trim().to_owned())
}

fn record_snapshot(
    state: &mut DraftState,
    scope: &str,
    id: &str,
    snapshot: &std::path::Path,
) -> bool {
    let Some((_, _, saved)) = state
        .pending
        .get_mut(scope)
        .and_then(|items| items.iter_mut().find(|(item, _, _)| item == id))
    else {
        return false;
    };
    *saved = Some(snapshot.to_owned());
    let paths = durable_paths(
        state.ordered.get(scope).map_or(&[], Vec::as_slice),
        state.pending.get(scope).expect("pending entry exists"),
    );
    let draft = state
        .drafts
        .entry(scope.to_owned())
        .or_insert_with(Composer::empty_draft);
    draft.attachments = paths;
    draft.request_id = uuid::Uuid::new_v4().to_string();
    true
}

fn draft_is_unchanged(
    state: &DraftState,
    current: Option<&str>,
    scope: &str,
    expected: &ComposerDraft,
) -> bool {
    current == Some(scope) && matches_submission(state, scope, expected)
}

fn matches_submission(state: &DraftState, scope: &str, expected: &ComposerDraft) -> bool {
    state.drafts.get(scope) == Some(expected)
        && !state.pending.get(scope).is_some_and(|p| !p.is_empty())
}

/// A send may finish after its chat stopped owning the input. The caller holds
/// the draft I/O lock so an outstanding writer cannot restore the accepted edit.
fn retire_submitted_draft(
    state: &Mutex<DraftState>,
    store: &ComposerDraftStore,
    scope: &str,
    expected: &ComposerDraft,
) -> bool {
    let mut drafts = state.lock().unwrap_or_else(|e| e.into_inner());
    if !matches_submission(&drafts, scope, expected) {
        return false;
    }
    drafts.drafts.remove(scope);
    drafts.ordered.remove(scope);
    drafts.dirty_scopes.remove(scope);
    drafts.save_errors.remove(scope);
    drop(drafts);
    // A second window may already have saved a newer edit to this scope.
    if let Err(err) = store.clear_if_matches(scope, expected) {
        log::warn!("Could not retire submitted composer draft: {err:#}");
        let mut drafts = state.lock().unwrap_or_else(|e| e.into_inner());
        drafts
            .errors
            .insert(scope.to_owned(), DRAFT_SAVE_ERROR.to_owned());
    }
    true
}

struct PendingText {
    message: ComposerMessage,
    // A chat may have no draft store. Even then, never restore into another chat.
    connection: u64,
    conversation: String,
    bot: Option<String>,
}

impl PendingText {
    fn belongs_to(&self, state: &AppState) -> bool {
        self.connection == state.connection_generation
            && self.conversation == state.active_conversation_id
            && self.bot == state.active_bot_id
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComposerLayout {
    Standard,
    OneRow,
    ArtifactThread,
}

pub struct Composer {
    app_state: Entity<AppState>,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) has_text: bool,
    attachments: Vec<Attachment>,
    /// What the user picked on the file's page ("Chorus, line 2"); it goes with the message.
    selection: Option<Picked>,
    /// The team works on the turn: an empty box offers Stop.
    working: bool,
    mention: Option<Mention>,
    group_members: Vec<String>,
    skills_enabled: bool,
    selected_skills: Vec<String>,
    skill_picker: Option<SkillPicker>,
    skill_picker_loaded: bool,
    /// The host clears the box itself once the server took the message (`finish_send_for`), so a
    /// failed send keeps the text; while a send is out, another one waits.
    hold_until_sent: bool,
    /// Direct chats show text in the transcript immediately. Keep each submission
    /// separate from the next edit until its acknowledgement arrives.
    optimistic_text: bool,
    pending_text: HashMap<String, PendingText>,
    /// The text of the send that is out, when the host holds the box.
    in_flight: Option<ComposerMessage>,
    retry_draft: Option<(String, Vec<Attachment>, String)>,
    draft_scope: Option<String>,
    draft_state: Arc<Mutex<DraftState>>,
    draft_io_lock: Arc<Mutex<()>>,
    restoring_draft: bool,
    draft_error: Option<String>,
    legacy_note_draft: bool,
    draft_load_failed: bool,
    drag_over: bool,
    drag_icon: KitIcon,
    drag_label: String,
    layout: ComposerLayout,
    /// The box lies on a sheet of the system's glass.
    on_glass: bool,
    id: SharedString,

    pub(crate) dictation_phase: DictationPhase,
    pub(crate) dictation_error: Option<String>,
    pub(crate) dictation_nonce: u64,
    pub(crate) dictation: Option<ActiveDictation>,
    pub(crate) dictation_task: Option<gpui::Task<()>>,
    dictation_started: Option<Instant>,
    /// What the open @ menu was built from (see [`mention_spaces_key`]): Spaces load the first
    /// time @ is typed, and the menu fills in as they arrive.
    mention_spaces: (bool, usize, usize),

    _subscriptions: Vec<Subscription>,
}

/// How far Spaces have loaded for the @ menu: the list, and how many Spaces and file trees.
fn mention_spaces_key(state: &AppState) -> (bool, usize, usize) {
    if !state.plugins.view_enabled("space") {
        return (false, 0, 0);
    }
    let spaces = &state.spaces;
    let trees = spaces
        .trees
        .values()
        .filter(|tree| tree.ready().is_some())
        .count();
    (spaces.loaded, spaces.list.len(), trees)
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Composer {
    pub fn new(
        app_state: Entity<AppState>,
        id: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .auto_grow(1, MAX_LINES)
                .submit_on_enter(true)
        });
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.on_change(cx),
                InputEvent::PressEnter { shift: false, .. } => {
                    if this.mention.is_some() {
                        this.pick_highlighted(window, cx);
                    } else if this.skill_picker.is_some() {
                        this.pick_highlighted_skill(window, cx);
                    } else {
                        this.send(window, cx);
                    }
                }
                _ => {}
            },
        );
        let spaces_sub = cx.observe(&app_state, |this: &mut Self, state, cx| {
            let mut changed = false;
            if this.mention.is_some() && mention_spaces_key(state.read(cx)) != this.mention_spaces {
                this.refresh_mention(cx);
                changed = true;
            }
            let skills_ready = matches!(state.read(cx).brain.skills, BrainLoad::Ready(_));
            if this.skill_picker.is_some() && skills_ready != this.skill_picker_loaded {
                this.refresh_skill_picker(cx);
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
        Self {
            app_state,
            input,
            has_text: false,
            attachments: Vec::new(),
            selection: None,
            working: false,
            mention: None,
            group_members: Vec::new(),
            skills_enabled: false,
            selected_skills: Vec::new(),
            skill_picker: None,
            skill_picker_loaded: false,
            hold_until_sent: false,
            optimistic_text: false,
            pending_text: HashMap::new(),
            in_flight: None,
            retry_draft: None,
            draft_scope: None,
            draft_state: Arc::new(Mutex::new(DraftState::default())),
            draft_io_lock: Arc::new(Mutex::new(())),
            restoring_draft: false,
            draft_error: None,
            legacy_note_draft: false,
            draft_load_failed: false,
            drag_over: false,
            drag_icon: KitIcon::Upload,
            drag_label: "Drop to attach".to_owned(),
            layout: ComposerLayout::Standard,
            on_glass: false,
            id: id.into(),
            dictation_phase: DictationPhase::Idle,
            dictation_error: None,
            dictation_nonce: 0,
            dictation: None,
            dictation_task: None,
            dictation_started: None,
            mention_spaces: (false, 0, 0),
            _subscriptions: vec![input_sub, spaces_sub],
        }
    }

    pub(crate) fn set_group_members(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.group_members != ids {
            self.group_members = ids;
            self.mention = None;
            cx.notify();
        }
    }

    pub(crate) fn with_skills(mut self) -> Self {
        self.skills_enabled = true;
        self
    }

    pub fn set_skills_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.skills_enabled != enabled {
            self.skills_enabled = enabled;
            if !enabled {
                self.skill_picker = None;
                self.selected_skills.clear();
            }
            cx.notify();
        }
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }

    /// Use when the host inserts outgoing text into the transcript on dispatch.
    pub fn optimistic_text(mut self) -> Self {
        self.optimistic_text = true;
        self
    }

    /// Keep the text until the host calls [`Self::finish_send_for`].
    pub fn hold_until_sent(mut self) -> Self {
        self.hold_until_sent = true;
        self
    }

    /// A box as small as a box can be, for a few quick words. Files still come in by pasting and
    /// dropping them.
    pub(crate) fn one_row(mut self) -> Self {
        self.layout = ComposerLayout::OneRow;
        self
    }

    /// Keep attachments, dictation and sending available beside the document.
    pub(crate) fn artifact_thread(mut self) -> Self {
        self.layout = ComposerLayout::ArtifactThread;
        self
    }

    pub(crate) fn on_glass(mut self, on_glass: bool) -> Self {
        self.on_glass = on_glass;
        self
    }

    /// Restore a conversation's editable draft. Pending file copies continue for their
    /// original scope even when the user navigates elsewhere.
    pub fn set_draft_scope(
        &mut self,
        scope: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft_scope == scope {
            return;
        }
        self.draft_scope = scope.clone();
        self.retry_draft = None;
        self.draft_error = None;
        self.draft_load_failed = false;
        let mut load_error = None;
        let draft = scope.as_ref().and_then(|key| {
            let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.drafts.contains_key(key) {
                match ComposerDraftStore::default().load(key) {
                    Ok(Some(draft)) => {
                        state.drafts.insert(key.clone(), draft);
                    }
                    Ok(None) => {}
                    Err(err) => load_error = Some(err),
                }
            }
            state
                .drafts
                .get(key)
                .cloned()
                .map(|draft| (draft, state.ordered.get(key).cloned()))
        });
        if let Some(err) = load_error {
            log::error!("Could not load composer draft: {err:#}");
            self.draft_load_failed = true;
            self.draft_error = Some(
                "Could not load this draft. Check storage and reopen this conversation.".into(),
            );
        }
        if let Some(scope) = &scope {
            let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(error) = state.errors.remove(scope) {
                self.draft_error = Some(error);
            } else if !self.draft_load_failed
                && let Some(error) = state.save_errors.get(scope).cloned()
            {
                self.draft_error = Some(error);
            }
        }
        // Returning to a chat before the server replies must not redisplay the send.
        let draft = draft.filter(|(draft, _)| !self.pending_text.contains_key(&draft.request_id));
        let (draft, ordered) = draft.unwrap_or_else(|| (Self::empty_draft(), None));
        self.show_draft(&draft, ordered, window, cx);
    }

    fn show_draft(
        &mut self,
        draft: &ComposerDraft,
        ordered: Option<Vec<Attachment>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.legacy_note_draft = draft.group_note;
        let mut content = InputContent::new(draft.text.clone());
        for token in &draft.tokens {
            match content.clone().with_token(
                token.start..token.end,
                InlineToken::new(token.id.clone(), token.text.clone()),
            ) {
                Ok(updated) => content = updated,
                Err(err) => log::warn!("Could not restore composer mention: {err:?}"),
            }
        }
        self.restoring_draft = true;
        self.input
            .update(cx, |input, cx| input.set_value(content, window, cx));
        self.restoring_draft = false;
        self.has_text = !draft.text.trim().is_empty();
        self.attachments = ordered.unwrap_or_else(|| {
            draft
                .attachments
                .iter()
                .map(|path| Attachment::from_path(path))
                .collect()
        });
        self.selected_skills = if self.skills_enabled {
            draft.skill_names.clone()
        } else {
            Vec::new()
        };
        self.mention = None;
        self.skill_picker = None;
        cx.notify();
    }

    fn empty_draft() -> ComposerDraft {
        ComposerDraft {
            text: String::new(),
            attachments: Vec::new(),
            tokens: Vec::new(),
            request_id: uuid::Uuid::new_v4().to_string(),
            group_note: false,
            skill_names: Vec::new(),
        }
    }

    fn enqueue_draft(&mut self, text: &str, cx: &gpui::App) -> bool {
        if self.restoring_draft || self.draft_load_failed {
            return false;
        }
        let Some(scope) = &self.draft_scope else {
            return false;
        };
        let input = self.input.read(cx);
        let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
        let pending = state.pending.get(scope).cloned().unwrap_or_default();
        state
            .ordered
            .insert(scope.clone(), self.attachments.clone());
        let old = state
            .drafts
            .get(scope)
            .cloned()
            .unwrap_or_else(Self::empty_draft);
        let mut draft = ComposerDraft {
            text: text.to_owned(),
            attachments: durable_paths(&self.attachments, &pending),
            tokens: input
                .tokens()
                .iter()
                .map(|span| ComposerToken {
                    start: span.range().start,
                    end: span.range().end,
                    id: span.token().id().to_string(),
                    text: span.token().text().to_string(),
                })
                .collect(),
            request_id: old.request_id.clone(),
            group_note: self.legacy_note_draft,
            skill_names: if self.skills_enabled {
                self.selected_skills.clone()
            } else {
                Vec::new()
            },
        };
        if draft_payload_text(&draft)
            .zip(draft_payload_text(&old))
            .is_none_or(|(new, old)| new != old)
            || draft.attachments != old.attachments
            || draft.skill_names != old.skill_names
            || old.request_id.is_empty()
            || self.pending_text.contains_key(&old.request_id)
        {
            draft.request_id = uuid::Uuid::new_v4().to_string();
        }
        if draft == old
            && state.drafts.contains_key(scope)
            && !state.dirty_scopes.contains_key(scope)
            && self.draft_error.is_none()
        {
            return false;
        }
        let rev = state.next_revision;
        state.next_revision = state.next_revision.wrapping_add(1);
        state.drafts.insert(scope.clone(), draft);
        state.dirty_scopes.insert(scope.clone(), rev);
        true
    }

    fn sync_draft_save_error_silent(&mut self) -> bool {
        if self.draft_load_failed {
            return false;
        }
        let state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
        let next = self
            .draft_scope
            .as_ref()
            .and_then(|scope| state.save_errors.get(scope).cloned());
        match next {
            Some(err) if self.draft_error.as_deref() != Some(err.as_str()) => {
                self.draft_error = Some(err);
                true
            }
            None if self.draft_error.as_deref() == Some(DRAFT_SAVE_ERROR) => {
                self.draft_error = None;
                true
            }
            _ => false,
        }
    }

    fn sync_draft_save_error(&mut self, cx: &mut Context<Self>) {
        if self.sync_draft_save_error_silent() {
            cx.notify();
        }
    }

    fn persist_draft_with_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if !self.enqueue_draft(text, cx) {
            return;
        }
        let should_spawn = {
            let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
            if state.writer_active {
                false
            } else {
                state.writer_active = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let state = self.draft_state.clone();
        let io_lock = self.draft_io_lock.clone();
        let guard = crate::client::cache::staging::begin();
        let task = cx.background_executor().spawn(async move {
            loop {
                while save_one_dirty_draft(&state, &io_lock).is_some() {}
                let mut locked = state.lock().unwrap_or_else(|e| e.into_inner());
                if locked.dirty_scopes.is_empty() {
                    locked.writer_active = false;
                    break;
                }
            }
            drop(guard);
        });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |this, cx| {
                this.sync_draft_save_error(cx);
            });
        })
        .detach();
    }

    fn persist_draft(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        self.persist_draft_with_text(&text, cx);
    }

    fn persist_draft_sync(&mut self, cx: &gpui::App) {
        let text = self.input.read(cx).value().to_string();
        self.enqueue_draft(&text, cx);
        flush_pending_drafts(&self.draft_state, &self.draft_io_lock);
        self.sync_draft_save_error_silent();
    }

    pub fn finish_send_for(
        &mut self,
        request_id: &str,
        ok: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sent) = self.pending_text.remove(request_id) {
            if let Some((scope, expected)) = sent.message.draft {
                if ok {
                    // A fast acknowledgement may beat the background save. Make
                    // sure the compare-and-clear sees the latest manifest.
                    flush_pending_drafts(&self.draft_state, &self.draft_io_lock);
                    let _io = self.draft_io_lock.lock().unwrap_or_else(|e| e.into_inner());
                    retire_submitted_draft(
                        &self.draft_state,
                        &ComposerDraftStore::default(),
                        &scope,
                        &expected,
                    );
                } else {
                    let unchanged = {
                        let state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                        draft_is_unchanged(&state, self.draft_scope.as_deref(), &scope, &expected)
                    };
                    if unchanged
                        && self.input.read(cx).value().is_empty()
                        && self.attachments.is_empty()
                    {
                        self.show_draft(&expected, None, window, cx);
                    }
                }
            } else if !ok
                && sent.belongs_to(self.app_state.read(cx))
                && self.draft_scope.is_none()
                && self.attachments.is_empty()
                && self.input.read(cx).value().is_empty()
                && self.pending_text.is_empty()
            {
                self.input.update(cx, |input, cx| {
                    input.set_value(sent.message.text, window, cx)
                });
                self.has_text = true;
            }
            cx.notify();
            return;
        }
        if self
            .in_flight
            .as_ref()
            .is_none_or(|sent| sent.request_id != request_id)
        {
            return;
        }
        let sent = self.in_flight.take().expect("checked above");
        if ok {
            self.retry_draft = None;
            let unchanged = sent.draft.as_ref().map_or_else(
                || {
                    self.draft_scope.is_none()
                        && self.message_text(cx) == sent.text
                        && self.attachments == sent.attachments
                },
                |(scope, expected)| {
                    let state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                    draft_is_unchanged(&state, self.draft_scope.as_deref(), scope, expected)
                },
            );
            if unchanged {
                self.clear(window, cx);
            }
            if let Some((scope, expected)) = sent.draft {
                let _io = self.draft_io_lock.lock().unwrap_or_else(|e| e.into_inner());
                if retire_submitted_draft(
                    &self.draft_state,
                    &ComposerDraftStore::default(),
                    &scope,
                    &expected,
                ) {
                    cx.notify();
                    return;
                }
                let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(mut current) = state.drafts.get(&scope).cloned()
                    && current.request_id == request_id
                {
                    // The accepted submission consumed this identity. Preserve edits made
                    // while it was pending, but give the remaining draft a fresh identity.
                    current.request_id = uuid::Uuid::new_v4().to_string();
                    let rev = state.dirty_scopes.get(&scope).copied();
                    state.drafts.insert(scope.clone(), current.clone());
                    drop(state);
                    let save_result = ComposerDraftStore::default().save(&scope, &current);
                    let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                    match save_result {
                        Ok(()) => {
                            if rev.is_some() && state.dirty_scopes.get(&scope).copied() == rev {
                                state.dirty_scopes.remove(&scope);
                            }
                            state.save_errors.remove(&scope);
                        }
                        Err(err) => {
                            log::error!("Could not save remaining composer draft: {err:#}");
                            let message = DRAFT_SAVE_ERROR.to_owned();
                            state.save_errors.insert(scope.clone(), message.clone());
                            if self.draft_scope.as_deref() == Some(scope.as_str()) {
                                self.draft_error = Some(message);
                            } else {
                                state.errors.insert(scope, message);
                            }
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn set_working(&mut self, working: bool, cx: &mut Context<Self>) {
        if self.working != working {
            self.working = working;
            cx.notify();
        }
    }

    pub fn selection(&self) -> Option<&Picked> {
        self.selection.as_ref()
    }

    pub fn set_selection(&mut self, selection: Option<Picked>, cx: &mut Context<Self>) {
        if self.selection != selection {
            self.selection = selection;
            cx.notify();
        }
    }

    /// Writes `text` in the box for the user to send, unless they have written something there.
    pub fn suggest(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).value().trim().is_empty() {
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
            self.has_text = true;
        }
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Clears the box after a send the server accepted.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.legacy_note_draft = false;
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.attachments.clear();
        self.selected_skills.clear();
        self.retry_draft = None;
        self.has_text = false;
        self.mention = None;
        self.skill_picker = None;
        if let Some(scope) = &self.draft_scope {
            self.draft_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .remove(scope);
        }
        self.persist_draft_sync(cx);
        cx.notify();
    }

    pub fn add_pasted_bytes(&mut self, filename: String, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.draft_load_failed || bytes.is_empty() {
            return;
        }
        let origin_scope = self.draft_scope.clone();
        let guard = crate::client::cache::staging::begin();
        let task = cx.background_executor().spawn(async move {
            let result = ComposerDraftStore::default().snapshot_bytes(&filename, &bytes);
            drop(guard);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.draft_scope != origin_scope {
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        let attachment = Attachment::from_path(&snapshot);
                        if !this.attachments.contains(&attachment) {
                            this.attachments.push(attachment);
                            this.persist_draft(cx);
                        }
                    }
                    Err(err) => {
                        log::error!("Could not save pasted attachment: {err:#}");
                        this.draft_error =
                            Some("Could not save the pasted attachment. Try again.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_attachments(
        &mut self,
        paths: impl IntoIterator<Item = std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.draft_load_failed {
            return;
        }
        for path in paths {
            let attachment = Attachment::from_path(&path);
            if self.attachments.contains(&attachment) {
                continue;
            }
            self.attachments.push(attachment);
            let Some(scope) = self.draft_scope.clone() else {
                continue;
            };
            let id = uuid::Uuid::new_v4().to_string();
            {
                let mut state = self.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                state.pending.entry(scope.clone()).or_default().push((
                    id.clone(),
                    path.clone(),
                    None,
                ));
            }
            self.persist_draft(cx);
            let state = self.draft_state.clone();
            let io_lock = self.draft_io_lock.clone();
            let guard = crate::client::cache::staging::begin();
            let task = cx.background_executor().spawn(async move {
                let mut result = ComposerDraftStore::default().snapshot(&path);
                let _io = io_lock.lock().unwrap_or_else(|e| e.into_inner());
                let (still_pending, save_payload) = {
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    let still_pending = state
                        .pending
                        .get(&scope)
                        .is_some_and(|items| items.iter().any(|(item, _, _)| item == &id));
                    let save_payload = if still_pending {
                        if let Ok(snapshot) = &result {
                            record_snapshot(&mut state, &scope, &id, snapshot);
                            let rev = state.next_revision;
                            state.next_revision = state.next_revision.wrapping_add(1);
                            state.dirty_scopes.insert(scope.clone(), rev);
                            let draft = state
                                .drafts
                                .get(&scope)
                                .cloned()
                                .expect("snapshot updated draft");
                            Some((snapshot.clone(), draft, rev))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    (still_pending, save_payload)
                };
                if let Some((snapshot, draft, rev)) = save_payload {
                    let save_result = ComposerDraftStore::default().save(&scope, &draft);
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    match save_result {
                        Ok(()) => {
                            if state.dirty_scopes.get(&scope) == Some(&rev) {
                                state.dirty_scopes.remove(&scope);
                            }
                            state.save_errors.remove(&scope);
                        }
                        Err(err) => {
                            log::error!("Could not save attached file: {err:#}");
                            if let Some(current) = state.drafts.get_mut(&scope) {
                                current.attachments.retain(|path| path != &snapshot);
                            }
                            result = Err(err);
                        }
                    }
                }
                if still_pending && result.is_err() {
                    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some((_, _, saved)) = state
                        .pending
                        .get_mut(&scope)
                        .and_then(|items| items.iter_mut().find(|(item, _, _)| item == &id))
                    {
                        *saved = None;
                    }
                }
                drop(_io);
                drop(guard);
                (scope, path, id, result, still_pending)
            });
            cx.spawn(async move |this, cx| {
                let (scope, path, id, result, still_pending) = task.await;
                let _ = this.update(cx, |this, cx| {
                    if !still_pending {
                        return;
                    }
                    {
                        let mut state = this.draft_state.lock().unwrap_or_else(|e| e.into_inner());
                        if !state
                            .pending
                            .get(&scope)
                            .is_some_and(|items| items.iter().any(|(item, _, _)| item == &id))
                        {
                            return;
                        }
                        if let Some(items) = state.pending.get_mut(&scope) {
                            items.retain(|(item, _, _)| item != &id);
                        }
                        if let Some(items) = state.ordered.get_mut(&scope)
                            && let Some(index) = items
                                .iter()
                                .position(|item| item.path == path.to_string_lossy())
                        {
                            match &result {
                                Ok(snapshot) => items[index] = Attachment::from_path(snapshot),
                                Err(_) => {
                                    items.remove(index);
                                }
                            }
                        }
                        if result.is_err() && this.draft_scope.as_ref() != Some(&scope) {
                            state.errors.insert(
                                scope.clone(),
                                "Could not save the attachment. Please attach it again.".into(),
                            );
                        }
                    }
                    if this.draft_scope.as_ref() != Some(&scope) {
                        return;
                    }
                    if let Some(index) = this
                        .attachments
                        .iter()
                        .position(|a| a.path == path.to_string_lossy())
                    {
                        match result {
                            Ok(snapshot) => {
                                this.attachments[index] = Attachment::from_path(&snapshot);
                                this.sync_draft_save_error_silent();
                            }
                            Err(err) => {
                                this.attachments.remove(index);
                                log::error!("Could not copy attachment: {err:#}");
                                this.draft_error = Some(
                                    "Could not save the attachment. Please attach it again.".into(),
                                );
                            }
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.persist_draft(cx);
        cx.notify();
    }

    fn on_change(&mut self, cx: &mut Context<Self>) {
        let prev_has_text = self.has_text;
        let prev_had_mention = self.mention.is_some();
        let prev_had_skill = self.skill_picker.is_some();
        let prev_error = self.draft_error.is_some();
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.cursor())
        };
        self.has_text = !text.trim().is_empty();
        self.persist_draft_with_text(&text, cx);
        self.refresh_mention_with_text(&text, cursor, cx);
        self.refresh_skill_picker_with_text(&text, cursor, cx);
        if self.has_text != prev_has_text
            || prev_had_mention
            || self.mention.is_some()
            || prev_had_skill
            || self.skill_picker.is_some()
            || self.draft_error.is_some() != prev_error
        {
            cx.notify();
        }
    }

    fn refresh_skill_picker(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.cursor())
        };
        self.refresh_skill_picker_with_text(&text, cursor, cx);
    }

    fn refresh_skill_picker_with_text(
        &mut self,
        text: &str,
        cursor: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.skills_enabled
            || self.layout != ComposerLayout::Standard
            || self.mention.is_some()
            || self.selected_skills.len() >= MAX_SELECTED_SKILLS
        {
            self.skill_picker = None;
            return;
        }
        let no_slash = self.skill_picker.is_none()
            && !text
                .get(..cursor)
                .is_some_and(|before| before.contains('/'));
        let query = if no_slash {
            None
        } else {
            skill_query(text, cursor)
        };
        let Some((slash, query)) = query else {
            self.skill_picker = None;
            return;
        };
        self.app_state
            .update(cx, |state, cx| state.ensure_skills(cx));
        let (loaded, items) = match &self.app_state.read(cx).brain.skills {
            BrainLoad::Ready(skills) => {
                (true, matching_skills(skills, &self.selected_skills, query))
            }
            _ => (false, Vec::new()),
        };
        self.skill_picker_loaded = loaded;
        let highlighted = self
            .skill_picker
            .as_ref()
            .filter(|p| p.slash == slash)
            .map_or(0, |p| p.highlighted)
            .min(items.len().saturating_sub(1));
        self.skill_picker = Some(SkillPicker {
            slash,
            items,
            highlighted,
        });
    }

    fn pick_highlighted_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(skill) = self
            .skill_picker
            .as_ref()
            .and_then(|p| p.items.get(p.highlighted).cloned())
        else {
            self.skill_picker = None;
            cx.notify();
            return;
        };
        self.pick_skill(skill.name, window, cx);
    }

    fn pick_skill(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slash) = self.skill_picker.as_ref().map(|p| p.slash) else {
            return;
        };
        let cursor = self.input.read(cx).cursor();
        self.input.update(cx, |input, cx| {
            input.set_selected_range(slash..cursor, cx);
            input.replace("", window, cx);
        });
        if self.selected_skills.len() < MAX_SELECTED_SKILLS
            && !self.selected_skills.iter().any(|s| s == &name)
        {
            self.selected_skills.push(name);
        }
        self.skill_picker = None;
        self.has_text = !self.input.read(cx).value().trim().is_empty();
        self.persist_draft(cx);
        cx.notify();
    }

    /// Builds the @ menu for the text at the cursor; the first @ asks for Spaces.
    fn refresh_mention(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.cursor())
        };
        self.refresh_mention_with_text(&text, cursor, cx);
    }

    fn refresh_mention_with_text(&mut self, text: &str, cursor: usize, cx: &mut Context<Self>) {
        let no_tag = self.mention.is_none()
            && !text
                .get(..cursor)
                .is_some_and(|before| before.contains('@'));
        let query = if self.layout == ComposerLayout::OneRow || no_tag {
            None
        } else {
            mention_query(text, cursor)
        };
        if query.is_some() {
            self.app_state
                .update(cx, |state, cx| state.ensure_spaces(cx));
            self.mention_spaces = mention_spaces_key(self.app_state.read(cx));
        }
        self.mention = query.map(|(at, query)| {
            let state = self.app_state.read(cx);
            let list = mention::with_members(
                if state.plugins.view_enabled("space") {
                    mention_items(&state.spaces, query)
                } else {
                    Default::default()
                },
                &self.group_members,
                &state.agents,
                query,
            );
            let highlighted = self
                .mention
                .as_ref()
                .filter(|m| m.at == at)
                .map_or(0, |m| m.highlighted);
            Mention {
                at,
                highlighted: highlighted.min(list.items.len().saturating_sub(1)),
                list,
            }
        });
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if let Some(mention) = self.mention.as_mut().filter(|m| !m.list.items.is_empty()) {
            let len = mention.list.items.len() as isize;
            mention.highlighted = (mention.highlighted as isize + delta).rem_euclid(len) as usize;
            cx.notify();
            return true;
        }
        if let Some(picker) = self.skill_picker.as_mut().filter(|p| !p.items.is_empty()) {
            let len = picker.items.len() as isize;
            picker.highlighted = (picker.highlighted as isize + delta).rem_euclid(len) as usize;
            cx.notify();
            return true;
        }
        false
    }

    fn pick_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .mention
            .as_ref()
            .and_then(|m| m.list.items.get(m.highlighted).cloned())
        else {
            self.mention = None;
            cx.notify();
            return;
        };
        self.pick(item, window, cx);
    }

    /// Tags a file, folder or Space at the `@query`, or walks into a folder.
    fn pick(&mut self, item: MentionItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.mention.as_ref().map(|m| m.at) else {
            return;
        };
        let cursor = self.input.read(cx).cursor();
        if let MentionItem::Bot { slug, .. } = &item {
            self.input.update(cx, |input, cx| {
                input.set_selected_range(at..cursor, cx);
                input.replace(format!("@{slug} "), window, cx);
            });
            self.mention = None;
            self.persist_draft(cx);
            cx.notify();
            return;
        }
        if item.walks_in() {
            if let Some(query) = walk_query(&item) {
                self.input.update(cx, |input, cx| {
                    input.set_selected_range(at + 1..cursor, cx);
                    input.replace(query, window, cx);
                });
            }
            return;
        }
        let label = format!("@{}", item.token_label());
        let token = InlineToken::new(item.token_id(), label.clone());
        self.input.update(cx, |input, cx| {
            if input
                .replace_range_with_token(at..cursor, token, window, cx)
                .is_ok()
            {
                input.insert(" ", window, cx);
            }
        });
        self.mention = None;
        self.persist_draft(cx);
        cx.notify();
    }

    /// The text with each tag written out as its Space file link.
    fn message_text(&self, cx: &gpui::App) -> String {
        let input = self.input.read(cx);
        let text = input.value().to_string();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for span in input.tokens() {
            let range = span.range();
            out.push_str(&text[last..range.start]);
            out.push_str(&token_reference(span.token().id(), span.token().text()));
            last = range.end;
        }
        out.push_str(&text[last..]);
        out.trim().to_owned()
    }

    fn copying_attachments(&self) -> bool {
        self.draft_scope.as_ref().is_some_and(|scope| {
            self.draft_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .get(scope)
                .is_some_and(|items| !items.is_empty())
        })
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let optimistic = self.optimistic_text && self.attachments.is_empty();
        if !optimistic {
            flush_pending_drafts(&self.draft_state, &self.draft_io_lock);
        }
        self.sync_draft_save_error_silent();
        if self.draft_error.is_some() && !self.draft_load_failed {
            self.persist_draft_sync(cx);
        }
        if self.draft_load_failed || self.draft_error.is_some() {
            cx.notify();
            return;
        }
        if self.dictation_phase.is_active()
            || (!self.app_state.read(cx).server_status.is_ready() && self.attachments.is_empty())
        {
            return;
        }
        let text = self.message_text(cx);
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.in_flight.is_some() || self.copying_attachments() {
            return;
        }
        let draft = self.draft_scope.as_ref().and_then(|scope| {
            self.draft_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drafts
                .get(scope)
                .cloned()
                .map(|draft| (scope.clone(), Arc::new(draft)))
        });
        let request_id = if let Some((_, draft)) = &draft {
            draft.request_id.clone()
        } else {
            match &self.retry_draft {
                Some((old_text, old_attachments, id))
                    if *old_text == text && *old_attachments == self.attachments =>
                {
                    id.clone()
                }
                _ => uuid::Uuid::new_v4().to_string(),
            }
        };
        self.retry_draft = Some((text.clone(), self.attachments.clone(), request_id.clone()));
        let message = ComposerMessage {
            text: text.clone(),
            attachments: self.attachments.clone(),
            skill_names: if self.skills_enabled {
                self.selected_skills.clone()
            } else {
                Vec::new()
            },
            request_id,
            draft,
        };
        if optimistic {
            let state = self.app_state.read(cx);
            self.pending_text.insert(
                message.request_id.clone(),
                PendingText {
                    message: message.clone(),
                    connection: state.connection_generation,
                    conversation: state.active_conversation_id.clone(),
                    bot: state.active_bot_id.clone(),
                },
            );
            // set_value is silent. Leave the durable draft intact until success
            // or a new edit, and never clear the next edit on acknowledgement.
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.selected_skills.clear();
            self.has_text = false;
            self.mention = None;
            self.skill_picker = None;
            self.legacy_note_draft = false;
            self.retry_draft = None;
            cx.emit(ComposerEvent::Send(message));
            cx.notify();
        } else if self.hold_until_sent || !self.attachments.is_empty() {
            self.in_flight = Some(message.clone());
            cx.emit(ComposerEvent::Send(message));
            cx.notify();
        } else {
            cx.emit(ComposerEvent::Send(message));
            self.clear(window, cx);
        }
    }

    fn attach_with_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| this.add_attachments(paths, cx));
            }
        })
        .detach();
    }

    /// The @ button: types `@` at the caret (after a space when it follows a word), so the picker
    /// opens just as typing `@` opens it.
    fn start_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mention.is_some() {
            self.input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let typed = {
            let input = self.input.read(cx);
            let text = input.value().to_string();
            mention_typing(text.get(..input.cursor()).unwrap_or_default())
        };
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.insert(typed, window, cx);
        });
        self.on_change(cx);
    }

    /// A quiet round toolbar button: the icon in `icon`, `fill` on hover, `selection` pressed.
    fn tool_button(
        &self,
        suffix: &str,
        icon: Icon,
        tooltip: &'static str,
        rush: RushTheme,
    ) -> SmoothDiv {
        div()
            .id(SharedString::from(format!("{}-{suffix}", self.id)))
            .flex_shrink_0()
            .size(px(ROUND))
            .rounded(RADIUS_PILL)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rush.icon)
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(tooltip).build(window, cx)
            })
            .child(icon.size(crate::theme::ICON_MD))
            .smooth()
            .hover_bg(rush.fill)
            .hover_text(rush.text)
            .active_bg(rush.selection)
    }

    /// The toolbar's left: attach files, then @ to tag a file (or mention a group member).
    fn render_tools(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let mention_tip = if self.group_members.is_empty() {
            "Tag a file or folder"
        } else {
            "Mention a member or tag a file"
        };
        h_flex()
            .gap_0p5()
            .child(
                self.tool_button(
                    "attach",
                    Icon::new(KitIcon::Paperclip),
                    "Attach files",
                    rush,
                )
                .on_click(cx.listener(|this, _, window, cx| this.attach_with_picker(window, cx))),
            )
            .child(
                self.tool_button("mention", Icon::new(KitIcon::AtSign), mention_tip, rush)
                    .on_click(cx.listener(|this, _, window, cx| this.start_mention(window, cx))),
            )
            .into_any_element()
    }

    fn render_mic(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let busy = matches!(
            self.dictation_phase,
            DictationPhase::Checking | DictationPhase::Connecting
        );
        self.tool_button("mic", Icon::new(KitIcon::Mic), "Dictate", rush)
            .when(busy, |button| button.opacity(DISABLED_OPACITY))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)))
            .into_any_element()
    }

    fn has_content(&self) -> bool {
        self.has_text || !self.attachments.is_empty()
    }

    /// The toolbar's last button. Send stays put: tonal while the box is empty, indigo once there
    /// is something to send. While the team works and the box is empty, Stop takes its place.
    fn render_send(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let id = self.id.clone();
        let base = |suffix: &str| {
            div()
                .id(SharedString::from(format!("{id}-{suffix}")))
                .flex_shrink_0()
                .size(px(ROUND))
                .rounded(RADIUS_PILL)
                .flex()
                .items_center()
                .justify_center()
        };
        let has_content = self.has_content();
        if self.working && !has_content {
            return base("stop")
                .cursor_pointer()
                .bg(rush.primary)
                .text_color(rush.on_primary)
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new("Stop").build(window, cx)
                })
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Stop)))
                .child(
                    div()
                        .size(px(9.0))
                        .rounded(crate::theme::RADIUS_MARK)
                        .bg(rush.on_primary),
                )
                .smooth()
                .hover_bg(rush.primary_hover)
                .active_bg(rush.primary_press)
                .into_any_element();
        }
        let server_ready =
            self.app_state.read(cx).server_status.is_ready() || !self.attachments.is_empty();
        let copying = self.copying_attachments();
        let sendable = has_content && !copying;
        base("send")
            .bg(if has_content {
                rush.primary
            } else {
                rush.tonal
            })
            .text_color(if has_content {
                rush.on_primary
            } else {
                rush.text_subtle
            })
            .when(has_content && (!server_ready || copying), |button| {
                button.opacity(DISABLED_OPACITY)
            })
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(if copying {
                    "Saving attachments…"
                } else {
                    "Send"
                })
                .build(window, cx)
            })
            .when(sendable, |button| {
                button
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            })
            .child(Icon::new(IconName::ArrowUp).size(crate::theme::ICON_MD))
            .smooth()
            .transition_bg()
            .transition_text()
            .when(sendable, |button| {
                button
                    .hover_bg(rush.primary_hover)
                    .active_bg(rush.primary_press)
            })
            .into_any_element()
    }

    /// The text, inset so its first letter lines up with the toolbar icons below.
    fn render_textarea(&self, rush: RushTheme, cx: &Context<Self>) -> gpui::Div {
        let this = cx.weak_entity();
        div()
            .w_full()
            .min_w_0()
            .px_0p5()
            .pt_1()
            .type_size(TYPE_BODY)
            .text_color(rush.text)
            .child(
                Textarea::new(&self.input)
                    .xsmall()
                    .type_size(TYPE_BODY)
                    .appearance(false)
                    .bordered(false)
                    .on_paste(move |clipboard, _window, cx| {
                        let Some(payload) = clipboard::extract_paste_payload(clipboard) else {
                            return false;
                        };
                        let _ = this.update(cx, |composer, cx| match payload {
                            clipboard::PastePayload::Files(paths) => {
                                composer.add_attachments(paths, cx);
                            }
                            clipboard::PastePayload::Image {
                                filename,
                                png_bytes,
                            } => {
                                composer.add_pasted_bytes(filename, png_bytes, cx);
                            }
                            clipboard::PastePayload::LongText { filename, bytes } => {
                                composer.add_pasted_bytes(filename, bytes, cx);
                            }
                        });
                        true
                    })
                    .token(move |context, _, _| {
                        let kind_icon = token_icon(context.token().id());
                        InputToken::new(context)
                            .icon(Icon::new(kind_icon))
                            .text_color(rush.accent_text)
                            .bg(rush.accent_surface)
                            .border_color(rush.accent_surface)
                    }),
            )
    }

    fn render_chips(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let chips = self.attachments.iter().enumerate().map(|(ix, a)| {
            let remove_id = SharedString::from(format!("{}-chip-{ix}", self.id));
            let remove_btn = div()
                .id(remove_id)
                .size(px(18.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(RADIUS_PILL)
                .cursor_pointer()
                .text_color(rush.icon)
                .smooth()
                .hover_bg(rush.fill)
                .hover_text(rush.text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if ix < this.attachments.len() {
                        let removed = this.attachments.remove(ix);
                        if let Some(scope) = &this.draft_scope
                            && let Some(items) = this
                                .draft_state
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .pending
                                .get_mut(scope)
                        {
                            items.retain(|(_, path, _)| path.to_string_lossy() != removed.path);
                        }
                        this.persist_draft(cx);
                        cx.notify();
                    }
                }))
                .child(Icon::new(IconName::Close).size(crate::theme::ICON_SM));

            if a.is_image() {
                let preview_tip = format!("{}, click to preview", a.name);
                let open_path = PathBuf::from(&a.path);
                let thumb = gpui::img(std::path::PathBuf::from(&a.path))
                    .size_full()
                    .rounded(crate::theme::RADIUS_LG)
                    .object_fit(gpui::ObjectFit::Cover)
                    .with_fallback(move || {
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(KitIcon::Image)
                                    .size(crate::theme::ICON_LG)
                                    .text_color(rush.icon),
                            )
                            .into_any_element()
                    });
                return div()
                    .id(SharedString::from(format!("{}-thumb-{ix}", self.id)))
                    .relative()
                    .size(px(64.0))
                    .flex_shrink_0()
                    .rounded(crate::theme::RADIUS_LG)
                    .bg(rush.item)
                    .border_1()
                    .border_color(rush.hair)
                    .overflow_hidden()
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(preview_tip.clone()).build(window, cx)
                    })
                    .on_click(move |_, _, _| {
                        let _ = open::that(&open_path);
                    })
                    .child(thumb)
                    .child(
                        div()
                            .absolute()
                            .top_1()
                            .right_1()
                            .rounded(RADIUS_PILL)
                            .bg(rush.raised)
                            .border_1()
                            .border_color(rush.hair)
                            .child(remove_btn.rounded(RADIUS_PILL)),
                    )
                    .into_any_element();
            }

            let category = a.category();
            let (badge_fg, badge_bg) = category.colors(rush);
            let display_name = if a.is_dir {
                format!("{}/", a.name)
            } else {
                a.name.clone()
            };
            let tooltip_name = format!("{display_name}, click to open");
            let open_path = PathBuf::from(&a.path);
            let subtitle = a.subtitle();
            h_flex()
                .id(SharedString::from(format!("{}-file-{ix}", self.id)))
                .h(px(64.0))
                .min_w(px(164.0))
                .max_w(px(228.0))
                .px_2p5()
                .gap_2p5()
                .items_center()
                .rounded(crate::theme::RADIUS_LG)
                .bg(rush.item)
                .border_1()
                .border_color(rush.hair)
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip_name.clone()).build(window, cx)
                })
                .on_click(move |_, _, _| {
                    let _ = open::that(&open_path);
                })
                .child(
                    div()
                        .size(px(40.0))
                        .flex_shrink_0()
                        .rounded(crate::theme::RADIUS_MD)
                        .bg(badge_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(category.icon())
                                .size(crate::theme::ICON_LG)
                                .text_color(badge_fg),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(display_name),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(subtitle),
                        ),
                )
                .child(remove_btn)
                .into_any_element()
        });
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .items_end()
            .children(chips)
            .into_any_element()
    }

    fn render_selected_skills(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let pills = self.selected_skills.iter().enumerate().map(|(ix, name)| {
            let label = format!("/{name}");
            let remove_id = SharedString::from(format!("{}-skill-rm-{ix}", self.id));
            h_flex()
                .h(px(22.0))
                .pl_2()
                .pr_0p5()
                .gap_1()
                .items_center()
                .rounded(RADIUS_PILL)
                .bg(rush.accent_surface)
                .type_size(TYPE_MICRO)
                .text_color(rush.accent_text)
                .child(Icon::new(KitIcon::Sparkles).size(crate::theme::ICON_SM))
                .child(label)
                .child(
                    crate::theme::corner_icon(remove_id, KitIcon::X, "Remove skill").on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if ix < this.selected_skills.len() {
                                this.selected_skills.remove(ix);
                                this.persist_draft(cx);
                                cx.notify();
                            }
                        }),
                    ),
                )
        });
        h_flex()
            .flex_wrap()
            .gap_1()
            .px_0p5()
            .children(pills)
            .into_any_element()
    }

    fn render_skill_picker(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.skill_picker.as_ref()?;
        let mut rows: Vec<AnyElement> = vec![
            div()
                .px_3()
                .pt_2()
                .pb_1()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("Skills")
                .into_any_element(),
        ];
        for (ix, skill) in picker.items.iter().enumerate() {
            let selected = ix == picker.highlighted;
            let name = skill.name.clone();
            let desc = skill.description.trim().to_owned();
            rows.push(
                h_flex()
                    .id(SharedString::from(format!("{}-skill-{ix}", self.id)))
                    .rounded(crate::theme::RADIUS_SM)
                    .mx_1()
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .bg(if selected {
                        rush.fill
                    } else {
                        gpui::transparent_black()
                    })
                    .smooth()
                    .transition_bg()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_skill(name.clone(), window, cx)
                    }))
                    .child(
                        Icon::new(KitIcon::Sparkles)
                            .size(crate::theme::ICON_MD)
                            .text_color(rush.icon),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(format!("/{}", skill.name)),
                    )
                    .when(!desc.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(desc),
                        )
                    })
                    .into_any_element(),
            );
        }
        if picker.items.is_empty() {
            let empty_text = if self.skill_picker_loaded {
                "No matching skills"
            } else {
                "Loading skills…"
            };
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(empty_text)
                    .into_any_element(),
            );
        }
        Some(
            floating_surface(v_flex(), &rush)
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb_1()
                .pb_1()
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_mention(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mention = self.mention.as_ref()?;
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some((space, folder)) = &mention.list.folder {
            rows.push(
                h_flex()
                    .h(px(30.0))
                    .px_3()
                    .gap_1()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(space.clone())
                    .child("/")
                    .child(div().text_color(rush.text).child(folder.clone()))
                    .child(
                        h_flex()
                            .ml_auto()
                            .gap_3()
                            .child("↵ pick")
                            .child("→ open folder"),
                    )
                    .into_any_element(),
            );
        } else if !mention.list.items.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(
                        if matches!(mention.list.items.first(), Some(MentionItem::Bot { .. })) {
                            "Group members"
                        } else {
                            "Recent files"
                        },
                    )
                    .into_any_element(),
            );
        }
        for (ix, item) in mention.list.items.iter().enumerate() {
            if ix > 0
                && matches!(mention.list.items[ix - 1], MentionItem::Bot { .. })
                && matches!(item, MentionItem::File { .. } | MentionItem::Folder { .. })
            {
                rows.push(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("Recent files")
                        .into_any_element(),
                );
            }
            let selected = ix == mention.highlighted;
            let (icon, name) = match item {
                MentionItem::Bot { name, .. } => (KitIcon::Users, name.clone()),
                MentionItem::WholeFolder { path, .. } => (
                    KitIcon::Folder,
                    format!(
                        "Tag the whole folder {}/",
                        crate::models::spaces::file_name(path)
                    ),
                ),
                MentionItem::Space(space) => (KitIcon::Folder, space.name.clone()),
                other => (kind_icon(other.kind()), other.token_label()),
            };
            let leading = if let MentionItem::Bot { id, .. } = item {
                let agent = self.app_state.read(cx).agents.iter().find(|a| &a.id == id);
                crate::views::chat::avatar::render_bot_avatar(agent, id, 20., cx)
            } else {
                Icon::new(icon)
                    .size(crate::theme::ICON_MD)
                    .text_color(rush.icon)
                    .into_any_element()
            };
            let item_for_click = item.clone();
            rows.push(
                h_flex()
                    .rounded(crate::theme::RADIUS_SM)
                    .id(SharedString::from(format!("{}-mention-{ix}", self.id)))
                    .mx_1()
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .bg(if selected {
                        rush.fill
                    } else {
                        gpui::transparent_black()
                    })
                    .smooth()
                    .transition_bg()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick(item_for_click.clone(), window, cx)
                    }))
                    .child(leading)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(item_place(item)),
                    )
                    .into_any_element(),
            );
        }
        if mention.list.items.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(if self.group_members.is_empty() {
                        "No files match"
                    } else {
                        "No members or files match"
                    })
                    .into_any_element(),
            );
        }
        Some(
            floating_surface(v_flex(), &rush)
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb_1()
                .pb_1()
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_dictation(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let listening = self.dictation_phase == DictationPhase::Listening;
        let finishing = self.dictation_phase == DictationPhase::Finalizing;
        let elapsed = self.dictation_started.map_or(0, |t| t.elapsed().as_secs());
        let timer = if listening {
            format!("{}:{:02}", elapsed / 60, elapsed % 60)
        } else {
            self.dictation_phase.label().to_owned()
        };
        // The wave runs the toolbar's whole width, from the text's inset to the timer. It is drawn
        // bar by bar so it fills any width; under Reduce Motion it holds still.
        let started = self.dictation_started;
        let moving = listening && crate::theme::motion_allowed(cx);
        let color = rush.accent;
        let wave = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let t = if moving {
                    started.map_or(0.0, |s| s.elapsed().as_secs_f32())
                } else {
                    0.0
                };
                let count = (bounds.size.width / px(WAVE_STEP)).floor().max(0.0) as usize;
                let middle = bounds.center().y;
                for i in 0..count {
                    let height = px(wave_bar_height(i, count, t));
                    let x = bounds.left() + px(i as f32 * WAVE_STEP);
                    window.paint_quad(
                        gpui::fill(
                            gpui::Bounds::new(
                                gpui::point(x, middle - height / 2.0),
                                gpui::size(px(WAVE_BAR), height),
                            ),
                            color,
                        )
                        .corner_radii(px(WAVE_BAR / 2.0)),
                    );
                }
            },
        )
        .flex_1()
        .min_w_0()
        .h(px(WAVE_HEIGHT));
        let cancel = self
            .tool_button(
                "dictation-cancel",
                Icon::new(IconName::Close),
                "Cancel dictation",
                rush,
            )
            .on_click(cx.listener(|this, _, _, cx| this.cancel_dictation(cx)));
        let done = div()
            .id(SharedString::from(format!("{}-dictation-done", self.id)))
            .size(px(ROUND))
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_PILL)
            .bg(rush.primary)
            .text_color(rush.on_primary)
            .when(!listening || finishing, |s| s.opacity(DISABLED_OPACITY))
            .when(listening && !finishing, |s| {
                s.cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.stop_dictation(cx)))
            })
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Finish dictation").build(window, cx)
            })
            .child(Icon::new(IconName::Check).size(crate::theme::ICON_MD));
        let timer = div()
            .flex_shrink_0()
            .px_1p5()
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text_subtle)
            .child(timer);
        v_flex()
            .w_full()
            .gap_0p5()
            .when(
                self.layout != ComposerLayout::OneRow || self.has_text,
                |rows| rows.child(self.render_textarea(rush, cx)),
            )
            .child(
                h_flex()
                    .h(px(ROUND))
                    .gap_0p5()
                    .items_center()
                    .child(div().flex_1().min_w_0().pl_1p5().flex().child(wave))
                    .child(timer)
                    .child(cancel)
                    .child(done),
            )
            .into_any_element()
    }
}

/// Dictation wave: 2px bars on a 4px pitch, up to 16px tall.
const WAVE_BAR: f32 = 2.0;
const WAVE_STEP: f32 = 4.0;
const WAVE_HEIGHT: f32 = 16.0;
const WAVE_REST: f32 = 3.0;

/// Bar `i` of `count` at `t` seconds: each bar swings at its own pace, like speech, and the
/// first and last few taper so the wave fades in and out at its ends.
fn wave_bar_height(i: usize, count: usize, t: f32) -> f32 {
    let x = i as f32;
    // Each bar has its own pace (0.6-1.2 s) and start, so neighbours never move in step, and a
    // slow swell travels along the wave.
    let pace = 0.6 + ((i * 37) % 11) as f32 * 0.06;
    let start = ((i * 7919) % 101) as f32 * 0.0622;
    let swing = (t * std::f32::consts::TAU / pace + start).sin().abs();
    let swell = 0.45 + 0.55 * (x * 0.09 - t * 1.4).sin().abs();
    let taper = ((i + 1).min(count.saturating_sub(i)) as f32 / 6.0).min(1.0);
    WAVE_REST + (WAVE_HEIGHT - WAVE_REST) * swing * swell * taper
}

/// What the @ button types at the caret: `@`, after a space when the caret ends a word, since
/// a picker opens only for an `@` that starts a word.
fn mention_typing(before_caret: &str) -> &'static str {
    if before_caret
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
    {
        " @"
    } else {
        "@"
    }
}

/// The icon a tag shows.
fn token_icon(token_id: &str) -> KitIcon {
    path_icon(token_id.split_once('\u{1f}').map_or("", |(_, p)| p))
}

/// The icon of what is at a path of a Space: a folder for a folder or the Space, else its file
/// kind's.
pub fn path_icon(path: &str) -> KitIcon {
    if path.is_empty() || !crate::models::spaces::file_name(path).contains('.') {
        KitIcon::Folder
    } else {
        kind_icon(FileKind::from_name(path))
    }
}

/// The icon each file kind wears in lists, chips and tags.
pub fn kind_icon(kind: FileKind) -> KitIcon {
    match kind {
        FileKind::Folder => KitIcon::Folder,
        FileKind::Canvas => KitIcon::PanelsTopLeft,
        FileKind::Slides => KitIcon::Presentation,
        FileKind::Song => KitIcon::Music,
        FileKind::Video | FileKind::Footage => KitIcon::Play,
        FileKind::Doc | FileKind::Text | FileKind::Pdf | FileKind::Office => KitIcon::FileText,
        FileKind::Table => KitIcon::Table,
        FileKind::Image => KitIcon::Image,
        FileKind::Audio => KitIcon::AudioLines,
        FileKind::Other => KitIcon::File,
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        flush_pending_drafts(&self.draft_state, &self.draft_io_lock);
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rush = *cx.rush_theme();
        let page = rush;
        if self.on_glass {
            rush = rush.on_glass();
        }
        if self.dictation_phase == DictationPhase::Listening && self.dictation_started.is_none() {
            self.dictation_started = Some(Instant::now());
        } else if !self.dictation_phase.is_active() {
            self.dictation_started = None;
        }
        if self.dictation_phase == DictationPhase::Listening {
            // The timer ticks while listening.
            window.request_animation_frame();
        }
        let body = if self.dictation_phase.is_active() {
            self.render_dictation(rush, cx)
        } else if self.layout != ComposerLayout::Standard {
            v_flex()
                .w_full()
                .gap_0p5()
                .when(!self.attachments.is_empty(), |this| {
                    this.child(self.render_chips(rush, cx))
                })
                .child(
                    h_flex()
                        .w_full()
                        .gap_0p5()
                        .items_end()
                        .when(self.layout == ComposerLayout::ArtifactThread, |row| {
                            row.child(
                                self.tool_button(
                                    "attach",
                                    Icon::new(KitIcon::Plus),
                                    "Attach files",
                                    rush,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.attach_with_picker(window, cx),
                                )),
                            )
                        })
                        .child(
                            self.render_textarea(rush, cx)
                                .flex_1()
                                .pb_1()
                                .when(self.layout == ComposerLayout::OneRow, |field| field.pl_2()),
                        )
                        .when(
                            self.layout == ComposerLayout::ArtifactThread
                                || !(self.has_content() || self.working),
                            |row| row.child(self.render_mic(rush, cx)),
                        )
                        .when(
                            self.layout == ComposerLayout::ArtifactThread
                                || self.has_content()
                                || self.working,
                            |row| row.child(self.render_send(rush, cx)),
                        ),
                )
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap_0p5()
                .when(!self.attachments.is_empty(), |this| {
                    this.child(self.render_chips(rush, cx))
                })
                .when(!self.selected_skills.is_empty(), |this| {
                    this.child(self.render_selected_skills(rush, cx))
                })
                .child(self.render_textarea(rush, cx))
                .child(
                    h_flex()
                        .h(px(ROUND))
                        .gap_0p5()
                        .items_center()
                        .child(self.render_tools(rush, cx))
                        .child(div().flex_1())
                        .child(self.render_mic(rush, cx))
                        .child(self.render_send(rush, cx)),
                )
                .into_any_element()
        };

        if self.drag_over && !cx.has_active_drag() {
            self.drag_over = false;
            self.drag_icon = KitIcon::Upload;
            self.drag_label = "Drop to attach".to_owned();
        }
        let drag_over = self.drag_over && cx.has_active_drag();
        let drag_icon = self.drag_icon;
        let drag_label = self.drag_label.clone();
        let field = div()
            .id(SharedString::from(format!("{}-field", self.id)))
            .relative()
            .w_full()
            .map(|field| {
                if self.layout == ComposerLayout::ArtifactThread {
                    field
                        .bg(rush.surface)
                        .rounded(RADIUS_SHEET)
                        .p_1()
                        .shadow(rush.shadow_control())
                        .when(!self.on_glass, |field| field.border_1())
                } else if self.layout == ComposerLayout::OneRow {
                    crate::theme::capsule_field(field, &rush).p_1()
                } else {
                    // Its corners turn around the centres of the round buttons in them.
                    field.bg(rush.surface).rounded(RADIUS_SHEET).p_1p5()
                }
            })
            .border_color(rush.hair2)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(rush.accent))
            .when(drag_over, |s| s.bg(rush.accent_surface))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // The whole box is the field: a click beside the text or between the
                    // toolbar buttons puts the caret in the text, as in the theme's text areas.
                    this.input.update(cx, |input, cx| input.focus(window, cx));
                }),
            )
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                    let over = event.bounds.contains(&event.event.position);
                    let paths = event.drag(cx).paths();
                    let (icon, label) = drop_overlay_copy(paths);
                    if over != this.drag_over || icon != this.drag_icon || label != this.drag_label
                    {
                        this.drag_over = over;
                        this.drag_icon = icon;
                        this.drag_label = label;
                        cx.notify();
                    }
                },
            ))
            .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                if this.drag_over {
                    this.drag_over = false;
                    this.drag_icon = KitIcon::Upload;
                    this.drag_label = "Drop to attach".to_owned();
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                this.drag_over = false;
                this.drag_icon = KitIcon::Upload;
                this.drag_label = "Drop to attach".to_owned();
                this.add_attachments(paths.paths().iter().cloned(), cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.move_highlight(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.move_highlight(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.mention.take().is_some() || this.skill_picker.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                } else if this.dictation_phase.is_active() {
                    this.cancel_dictation(cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if this.mention.is_some() {
                    this.pick_highlighted(window, cx);
                    cx.stop_propagation();
                } else if this.skill_picker.is_some() {
                    this.pick_highlighted_skill(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                // → walks into the highlighted folder.
                if event.keystroke.key == "right"
                    && let Some(item) = this
                        .mention
                        .as_ref()
                        .and_then(|m| m.list.items.get(m.highlighted).cloned())
                    && item.walks_in()
                {
                    this.pick(item, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(body)
            .when(drag_over, |this| {
                // Over the box while files are dragged in: what letting go does.
                let label = drag_label.clone();
                this.child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .rounded(if self.layout != ComposerLayout::Standard {
                            crate::theme::RADIUS_CAPSULE
                        } else {
                            RADIUS_LG
                        })
                        .bg(rush.accent_surface)
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.accent_text)
                        .child(Icon::new(drag_icon).size(crate::theme::ICON_LG))
                        .child(label),
                )
            })
            // The list floats over the page, on a face of its own.
            .children(self.render_mention(if self.on_glass { rush } else { page }, cx))
            .children(self.render_skill_picker(if self.on_glass { rush } else { page }, cx));

        v_flex()
            .w_full()
            .gap_1p5()
            .when(self.legacy_note_draft, |this| {
                this.child(div().px_1().type_size(TYPE_MICRO).text_color(rush.text_muted)
                    .child("This draft was saved as a note. Sending it may now notify group members."))
            })
            .when_some(self.draft_error.clone(), |this, message| {
                this.child(
                    h_flex()
                        .gap_2()
                        .px_1()
                        .items_center()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(Icon::new(IconName::CircleAlert).size(crate::theme::ICON_MD))
                        .child(div().flex_1().min_w_0().child(message)),
                )
            })
            .when_some(self.dictation_error.clone(), |this, message| {
                this.child(
                    h_flex()
                        .gap_2()
                        .px_1()
                        .items_center()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(Icon::new(IconName::CircleAlert).size(crate::theme::ICON_MD))
                        .child(div().flex_1().min_w_0().child(message))
                        .child(
                            div()
                                .id(SharedString::from(format!("{}-dictation-dismiss", self.id)))
                                .cursor_pointer()
                                .text_color(rush.text_subtle)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.dismiss_dictation_error(cx)),
                                )
                                .child(Icon::new(IconName::Close).size(crate::theme::ICON_SM)),
                        ),
                )
            })
            .when_some(self.selection.clone(), |this, selection| {
                this.child(
                    h_flex().child(
                        h_flex()
                            .max_w_full()
                            .pl_2()
                            .pr_0p5()
                            .py_0p5()
                            .gap_1()
                            .items_center()
                            .rounded(RADIUS_PILL)
                            .bg(rush.item)
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(format!("Selected: {}", selection.label)),
                            )
                            .child(
                                crate::theme::corner_icon(
                                    SharedString::from(format!("{}-selection-drop", self.id)),
                                    KitIcon::X,
                                    "Leave the selection out of the message",
                                )
                                .on_click(cx.listener(
                                    |_, _, _, cx| cx.emit(ComposerEvent::DropSelection),
                                )),
                            ),
                    ),
                )
            })
            .child(if self.layout != ComposerLayout::Standard {
                field.into_any_element()
            } else {
                EmbeddedField::new(field, self.input.clone())
                    .floating()
                    .into_any_element()
            })
    }
}

#[cfg(test)]
#[path = "composer_tests.rs"]
mod tests;
