//! A file as a page of My Space: one header with the file's place, its edits and what can be
//! done with it; the editor or the viewer for its kind; and the file's team chat at the side,
//! where the user writes and the bots split the work.

mod artifact;
pub(crate) use artifact::{check_artifact_edits, is_artifact_window, open_artifact};
mod buffer;
mod canvas;
mod cursors;
pub mod document;
mod export;
mod header;
mod leave;
mod open;
mod playback;
mod song;
mod table;
mod team;
mod video;
mod viewer;
pub(crate) use viewer::InlineMedia;

pub use leave::{Leave, LeaveNow};
pub use open::{FilePlace, FileRequest};

use std::future::Future;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};

use crate::models::canvas::CanvasState;
use crate::models::cursors::CursorBoard;
use crate::models::spaces::{FileDetail, FileKind, file_name};
use crate::state::AppState;
use crate::theme::{ActiveRushTheme as _, RushTheme};
use crate::views::composer::Picked;
use crate::views::groups::feed::GroupFeed;

/// How often an open file rereads what the server and the disk hold of it.
const POLL: Duration = Duration::from_secs(2);

/// Whatever a view of the platform does with its keys, these stay the app's.
#[cfg(target_os = "macos")]
fn keep_app_keys(view: &gpui::NativeView) {
    use crate::app_menu::{CloseWindow, Hide, Minimize, Quit};
    view.reserve_action::<CloseWindow>();
    view.reserve_action::<Quit>();
    view.reserve_action::<Hide>();
    view.reserve_action::<Minimize>();
}

/// Fixture seam for `capture_ui`: fills a page opened without a server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use gpui::{App, AppContext as _, Context, Entity, Window};

    use super::{AppState, FileKind, FilePage, FileRequest};
    use crate::models::canvas::CanvasState;
    use crate::models::cursors::CursorBoard;
    use crate::models::song::Song;
    use crate::models::spaces::FileDetail;

    thread_local! {
        static VIDEO_OUTPUT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    pub fn set_next_video_export(path: std::path::PathBuf) {
        VIDEO_OUTPUT.with(|dest| dest.replace(Some(path)));
    }

    pub(super) fn take_video_export() -> Option<std::path::PathBuf> {
        VIDEO_OUTPUT.with(|dest| dest.take())
    }

    /// What the page shows, in place of the server's answer.
    pub enum Contents {
        Document(String),
        Song(Box<Song>),
        /// A new project, or one that could not be read.
        Video {
            failed: bool,
        },
        /// A project cut from these files (path in the Space, file here), and its preview.
        Edit {
            project: Box<rushdino_video::Project>,
            sources: Vec<(String, std::path::PathBuf)>,
            preview: std::path::PathBuf,
        },
        Canvas(Box<CanvasState>, CursorBoard),
        /// A file on this computer, for the viewers.
        File(std::path::PathBuf),
    }

    pub fn fill(
        view: &Entity<FilePage>,
        detail: Option<FileDetail>,
        contents: Contents,
        window: &mut Window,
        cx: &mut App,
    ) {
        view.update(cx, |view, cx| {
            view.detail = detail;
            match contents {
                Contents::Document(body) => view.preview_document(&body, window, cx),
                Contents::Song(song) => view.song.load_fixture(*song),
                Contents::Video { failed } => view.preview_video(failed),
                Contents::Edit {
                    project,
                    sources,
                    preview,
                } => view.preview_edit(*project, sources, preview, cx),
                Contents::Canvas(canvas, cursors) => {
                    fill_canvas(view, *canvas, cursors, window, cx)
                }
                Contents::File(file) => {
                    view.viewer.fixture = Some(file);
                    view.load_viewer(cx);
                }
            }
            view.sync_selection(cx);
            cx.notify();
        });
    }

    /// Puts bots at work on the page.
    pub fn cursors(view: &Entity<FilePage>, cursors: CursorBoard, cx: &mut App) {
        view.update(cx, |view, cx| {
            view.cursors = cursors;
            cx.notify();
        });
    }

    /// Puts a group's detail in the file's team chat, in place of the server's answer.
    pub fn chat(view: &Entity<FilePage>, detail: serde_json::Value, cx: &mut App) {
        view.update(cx, |view, cx| {
            view.team.update(cx, |team, cx| team.fill(detail, cx));
        });
    }

    fn fill_canvas(
        view: &mut FilePage,
        canvas: CanvasState,
        cursors: CursorBoard,
        window: &Window,
        cx: &mut Context<FilePage>,
    ) {
        view.board.raster_density = f64::from(window.scale_factor());
        view.canvas_editor.fixture = true;
        view.live.draw_only();
        if let Some(detail) = &canvas.detail {
            for entry in detail.pages.iter().flat_map(|p| &p.frames) {
                let version = entry
                    .modified_at
                    .clone()
                    .unwrap_or_else(|| "fixture".into());
                view.canvas_editor
                    .versions
                    .insert(crate::models::canvas::frame_key(entry), version);
            }
        }
        view.canvas = canvas;
        view.draw_next(cx);
        view.cursors = cursors;
        view.draw_next(cx);
    }

    /// The page of a file on its own, as wide as its window, loading from the app's server.
    pub fn page(
        app_state: &Entity<AppState>,
        (space_id, path): (&str, &str),
        kind: FileKind,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FilePage> {
        app_state.update(cx, |state, _| state.sidebar.cover(true, None));
        cx.new(|cx| {
            FilePage::new(
                app_state.clone(),
                space_id.to_owned(),
                path.to_owned(),
                kind,
                window,
                cx,
            )
        })
    }

    /// What a page held after each save, newest first, with the text of the second newest on
    /// screen when `earlier` gives it.
    pub fn versions(
        view: &Entity<FilePage>,
        versions: Vec<crate::models::spaces::PageVersion>,
        earlier: Option<String>,
        cx: &mut App,
    ) {
        view.update(cx, |view, cx| {
            view.document.fill_versions(versions, earlier);
            cx.notify();
        });
    }

    /// The text the page runs now and what failed in it, or why it does not run.
    pub fn running_page(
        view: &Entity<FilePage>,
        cx: &App,
    ) -> Result<(Option<String>, Vec<String>), String> {
        view.read(cx).document.running_page()
    }

    /// Another file of the page's Space changed, as the watcher of the Space tells it.
    pub fn file_changed(view: &Entity<FilePage>, path: &str, cx: &mut App) {
        super::other_file_changed(view.downgrade(), path, cx);
    }

    /// What a canvas's board does now, or why its frames do not run.
    pub struct Board {
        /// How many times a frame has started, and whether one is starting.
        pub started: u64,
        pub starting: bool,
        /// Where the board's own origin is on it, and the zoom.
        pub view: [f64; 3],
        /// The picked frames, and the element with the lines it is on.
        pub frames: Vec<String>,
        pub place: Option<String>,
        pub problems: Vec<String>,
        pub error: Option<String>,
    }

    pub fn board(view: &Entity<FilePage>, cx: &App) -> Result<Board, String> {
        view.read(cx).board_now()
    }

    /// Runs a script in the board's page, in the app's own world.
    pub fn on_board(view: &Entity<FilePage>, script: &str, cx: &mut App) {
        view.update(cx, |view, _| view.run_on_board(script));
    }

    /// What an export comes to: the file, and what there is to say about it.
    pub type Exported = Result<(Vec<u8>, Option<String>), String>;

    /// Exports the file as the type the menu calls `label`, without asking where to.
    pub fn export(
        view: &Entity<FilePage>,
        label: &str,
        cx: &mut App,
    ) -> Result<futures::channel::oneshot::Receiver<Exported>, String> {
        view.update(cx, |view, cx| {
            let written = view.write_as(label, cx)?;
            let (send, file) = futures::channel::oneshot::channel();
            super::spawn_api(&view.app_state, cx, written, move |_, written, _| {
                let _ = send.send(written.map(|file| (file.bytes, file.note)));
            });
            Ok(file)
        })
    }

    /// Fills a field beside the board, as leaving it does.
    pub fn commit_field(view: &Entity<FilePage>, label: &str, written: &str, cx: &mut App) {
        view.update(cx, |view, cx| view.commit_named(label, written, cx));
    }

    /// Changes what the frames share: a value by its name (`--accent`), or a part of a class
    /// (`.title font-size`).
    pub fn commit_shared(view: &Entity<FilePage>, name: &str, written: &str, cx: &mut App) {
        view.update(cx, |view, cx| view.commit_shared_named(name, written, cx));
    }

    pub fn song_state(view: &Entity<FilePage>, cx: &App) -> (String, Option<Song>) {
        view.read(cx).song.fixture_state()
    }

    pub fn canvas_state(view: &Entity<FilePage>, cx: &App) -> CanvasState {
        view.read(cx).canvas.clone()
    }

    pub fn canvas_board_bounds(view: &Entity<FilePage>, cx: &App) -> gpui::Bounds<gpui::Pixels> {
        view.read(cx).board.scroll.bounds()
    }

    pub fn canvas_panel(view: &Entity<FilePage>, cx: &App) -> Option<&'static str> {
        let page = view.read(cx);
        page.canvas_panel_open()
            .then_some(match page.canvas_editor.panel {
                super::canvas::Panel::Properties => "Properties",
                super::canvas::Panel::Team => "Team",
            })
    }

    /// Puts the app on a file's page before its window opens, whatever was open before.
    pub fn request(state: &mut crate::state::AppState, space_id: &str, path: &str) {
        state.active_section = crate::state::NavSection::Spaces;
        state.file_page = None;
        state.file_request = Some(FileRequest::Open(super::FilePlace {
            space_id: space_id.to_owned(),
            path: path.to_owned(),
            from: crate::state::NavSection::Spaces,
        }));
    }
}

pub(crate) fn reload_open_page(page: gpui::WeakEntity<FilePage>, cx: &mut App) {
    let _ = page.update(cx, |this, cx| {
        if this.detached_reason.is_none() {
            this.load_contents(cx);
        }
    });
}

/// Tells the open page that another file of its Space changed.
pub(crate) fn other_file_changed(page: gpui::WeakEntity<FilePage>, path: &str, cx: &mut App) {
    let _ = page.update(cx, |this, cx| {
        let canvas = this.kind.holds_frames();
        if canvas {
            this.canvas_file_changed(path, cx);
        }
        #[cfg(target_os = "macos")]
        if !canvas {
            this.page_file_changed(path, cx);
        }
    });
}

pub(crate) fn rename_open_page(
    page: gpui::WeakEntity<FilePage>,
    new_path: String,
    cx: &mut App,
) -> bool {
    let Ok(handle) = page.read_with(cx, |this, _| this.window_handle) else {
        return false;
    };
    handle
        .update(cx, |_, window, cx| {
            page.update(cx, |this, cx| {
                if this.detached_reason.is_some() {
                    return false;
                }
                this.apply_renamed_path(new_path, window, cx);
                true
            })
            .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub(crate) fn detach_or_close_open_page(
    page: gpui::WeakEntity<FilePage>,
    reason: &str,
    cx: &mut App,
) {
    let reason = reason.to_owned();
    let _ = page.update(cx, |this, cx| {
        if this.unsaved(cx) {
            this.detach(reason, cx);
        } else {
            cx.emit(LeaveNow(Leave::Gone));
        }
    });
}

/// Runs `fut` on the app's Tokio runtime and hands its result to `view`.
pub(crate) fn spawn_api<V: 'static, F, T>(
    app_state: &Entity<AppState>,
    cx: &mut Context<V>,
    fut: F,
    done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    app_state.read(cx).runtime().spawn(async move {
        let _ = tx.send(fut.await);
    });
    cx.spawn(async move |this, cx| {
        if let Ok(result) = rx.await {
            let _ = this.update(cx, |view, cx| {
                done(view, result, cx);
                cx.notify();
            });
        }
    })
    .detach();
}

pub struct FilePage {
    artifact: Option<artifact::Panel>,
    app_state: Entity<AppState>,
    space_id: String,
    path: String,
    kind: FileKind,
    detail: Option<FileDetail>,
    /// The last error about the file itself, shown over its chat.
    error: Option<String>,
    /// The chat of the file's team.
    team: Entity<GroupFeed>,
    canvas: CanvasState,
    board: canvas::BoardState,
    canvas_editor: canvas::CanvasEditorState,
    live: canvas::Live,
    fields: canvas::Fields,
    inspector: canvas::Inspector,
    /// Incremented whenever the page retargets to a new path; every async callback checks this.
    path_epoch: u64,
    /// Set when an open file with unsaved edits becomes orphaned or changes kind on rename.
    detached_reason: Option<String>,
    /// The bots' cursors on the file, and what they can rest on.
    cursors: CursorBoard,
    marks: cursors::Marks,
    cursor_poll: cursors::CursorPollState,
    song: song::SongState,
    video: video::VideoState,
    document: document::DocumentState,
    export: export::ExportState,
    focus: FocusHandle,
    viewer: viewer::ViewerState,
    /// The page's width, as of the frame being drawn: the window's, once the app sidebar has
    /// slid away.
    width: f32,
    window_handle: gpui::AnyWindowHandle,
    /// The server connection the page opened on.
    connection: Option<crate::state::ServerIdentity>,
    /// Where the user goes once the pending save lands.
    leaving: Option<Leave>,
    /// The question about unsaved edits is up.
    asking: bool,
    _poll: Task<()>,
    /// Asks where the bots are.
    _cursor_poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl FilePage {
    pub(crate) fn editor_kind(&self) -> FileKind {
        self.kind
    }

    pub fn new(
        app_state: Entity<AppState>,
        space_id: String,
        path: String,
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(app_state, space_id, path, kind, None, window, cx)
    }

    fn build(
        app_state: Entity<AppState>,
        space_id: String,
        path: String,
        kind: FileKind,
        artifact: Option<artifact::Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let connection = app_state.read(cx).server_identity();
        let team = Self::team_chat(&app_state, (&space_id, &path), kind, window, cx);
        let document = document::DocumentState::new(kind, window, cx);
        let document_sub = document.subscribe(window, cx);
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                // A page whose Space was removed, or whose server was switched, goes.
                let polled = this.update(cx, |this, cx| {
                    if this.orphaned(cx) {
                        cx.emit(LeaveNow(Leave::Gone));
                        return false;
                    }
                    this.refresh(cx);
                    true
                });
                if !matches!(polled, Ok(true)) {
                    break;
                }
            }
        });
        let mut this = Self {
            artifact,
            app_state,
            space_id,
            path,
            kind,
            detail: None,
            error: None,
            team,
            canvas: CanvasState::default(),
            board: canvas::BoardState::default(),
            canvas_editor: canvas::CanvasEditorState::default(),
            live: canvas::Live::default(),
            fields: canvas::Fields::new(kind, window, cx),
            inspector: canvas::Inspector::new(kind, window, cx),
            path_epoch: 0,
            detached_reason: None,
            cursors: CursorBoard::default(),
            marks: cursors::Marks::default(),
            cursor_poll: cursors::CursorPollState::default(),
            song: song::SongState::default(),
            video: video::VideoState::new(kind, window, cx),
            document,
            export: export::ExportState::default(),
            viewer: viewer::ViewerState::default(),
            focus: cx.focus_handle(),
            width: 0.0,
            window_handle: window.window_handle(),
            connection,
            leaving: None,
            asking: false,
            _poll: poll,
            _cursor_poll: Self::poll_cursors(cx),
            _subscriptions: document_sub,
        };
        let weak = cx.entity().downgrade();
        if this.artifact.is_some() {
            this.reveal_artifact_thread();
            artifact::register(window, cx);
        } else {
            this.app_state
                .update(cx, |state, _| state.open_file_page = Some(weak));
        }
        let self_id = cx.entity_id();
        cx.on_release(move |this, cx| {
            this.app_state.update(cx, |state, _| {
                if state
                    .open_file_page
                    .as_ref()
                    .is_some_and(|w| w.entity_id() == self_id)
                {
                    state.open_file_page = None;
                }
            });
            this.viewer.close(cx);
            this.video.close(cx);
        })
        .detach();
        if let Some(detail) = this.connection.as_ref().and_then(|id| {
            crate::client::app_cache::load_file_detail(id, &this.space_id, &this.path)
        }) {
            this.apply_detail(detail, cx);
        }
        this.open(cx);
        this.load_contents(cx);
        this
    }

    fn api(&self, cx: &App) -> Option<std::sync::Arc<crate::client::ApiClient>> {
        self.app_state.read(cx).api.clone()
    }

    fn cache_detail(&self, detail: &FileDetail, cx: &App) {
        #[cfg(feature = "visual-snapshot")]
        if self.canvas_editor.fixture {
            return;
        }
        let Some(identity) = self.connection.clone() else {
            return;
        };
        let rt = self.app_state.read(cx).runtime().clone();
        let (space_id, path, cached) = (self.space_id.clone(), self.path.clone(), detail.clone());
        crate::client::app_cache::update_spaces(&identity, rt.handle(), |cache| {
            cache.put_file_detail(&space_id, &path, cached);
        });
    }

    /// Joins the file's team chat (the server makes it on first open).
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_open_file(&id, &path).await },
            |this, result, cx| match result {
                Ok(detail) => {
                    this.cache_detail(&detail, cx);
                    this.apply_detail(detail, cx);
                }
                Err(err) => {
                    if this.detail.is_none() {
                        this.error = Some(err.message);
                    }
                }
            },
        );
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.detail.is_none() {
            self.open(cx);
        } else if let Some(api) = self.api(cx) {
            let (id, path) = (self.space_id.clone(), self.path.clone());
            spawn_api(
                &self.app_state,
                cx,
                async move { api.space_file_detail(&id, &path).await },
                |this, result, cx| {
                    if let Ok(detail) = result {
                        this.cache_detail(&detail, cx);
                        this.apply_detail(detail, cx);
                    }
                },
            );
        }
        self.load_contents(cx);
        self.check_board(cx);
    }

    fn load_contents(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            FileKind::Canvas | FileKind::Slides => self.load_canvas(cx),
            FileKind::Song => self.load_song(cx),
            FileKind::Video => self.load_video(cx),
            FileKind::Doc | FileKind::Text | FileKind::Table => self.load_document(cx),
            _ => self.load_viewer(cx),
        }
    }

    fn apply_renamed_path(
        &mut self,
        new_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_kind = self.app_state.read(cx).file_kind(&self.space_id, &new_path);
        let old_is_mdx = self.path.to_ascii_lowercase().ends_with(".mdx");
        self.path_epoch = self.path_epoch.wrapping_add(1);
        self.path = new_path.clone();
        self.cursors = CursorBoard::default();
        self.cursor_poll = cursors::CursorPollState::default();
        self.team
            .update(cx, |team, cx| team.file_moved(&new_path, window, cx));
        let new_is_mdx = self.path.to_ascii_lowercase().ends_with(".mdx");
        if new_kind != self.kind {
            if self.unsaved(cx) {
                self.detach(
                    format!(
                        "This file was renamed to {} with a different type. Save a copy or go back.",
                        file_name(&self.path)
                    ),
                    cx,
                );
                return;
            }
            cx.emit(LeaveNow(Leave::Gone));
            if new_kind.opens_as_page() {
                let space_id = self.space_id.clone();
                let app_state = self.app_state.clone();
                cx.defer(move |cx| {
                    app_state.update(cx, |state, cx| {
                        state.open_file(&space_id, &new_path, cx);
                    });
                });
            }
            return;
        }
        let space_id = self.space_id.clone();
        self.app_state.update(cx, |state, cx| {
            if let Some(place) = state.file_page.as_mut() {
                place.path = self.path.clone();
            }
            state.load_space_tree(&space_id, cx);
        });
        if self.kind.holds_frames() {
            if self.canvas_editor.dirty() || self.is_editing_canvas_field(cx) {
                self.detach(
                    format!(
                        "This canvas was renamed to {}. Save a draft copy or go back.",
                        file_name(&self.path)
                    ),
                    cx,
                );
                return;
            }
            self.reset_canvas_for_retarget(window, cx);
        } else {
            match self.kind {
                FileKind::Doc | FileKind::Text | FileKind::Table => {
                    let clean = !self.document.dirty(cx);
                    let mdx_changed = old_is_mdx != new_is_mdx;
                    self.document.reset_for_retarget(
                        mdx_changed || clean,
                        clean,
                        mdx_changed && !new_is_mdx,
                    );
                    self.track_markdown_draft(cx);
                }
                FileKind::Song => self.song.reset_for_retarget(),
                FileKind::Video => self.video.reset_for_retarget(),
                _ => self.viewer.reset_for_retarget(),
            }
        }
        self.detached_reason = None;
        self.detail = None;
        self.error = None;
        if let Some(detail) = self.connection.as_ref().and_then(|id| {
            crate::client::app_cache::load_file_detail(id, &self.space_id, &self.path)
        }) {
            self.apply_detail(detail, cx);
        }
        self.open(cx);
        self.load_contents(cx);
        cx.notify();
    }

    fn detach(&mut self, reason: String, cx: &mut Context<Self>) {
        self.detached_reason = Some(reason);
        self.sync_selection(cx);
        cx.notify();
    }

    /// The page left the screen while the app shows another section: sound and pictures stop,
    /// edits stay.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        self.song.stop();
        self.video.pause();
        self.viewer.pause();
        self.document.hidden();
        self.hide_board(true, cx);
        cx.notify();
    }

    fn save_contents(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            FileKind::Song => self.save_song(cx),
            FileKind::Video => self.save_video(cx),
            FileKind::Canvas | FileKind::Slides => self.save_canvas(cx),
            FileKind::Doc | FileKind::Text | FileKind::Table => self.save_document(cx),
            _ => {}
        }
    }

    fn apply_detail(&mut self, detail: FileDetail, cx: &mut Context<Self>) {
        if let Some(group) = &detail.file.group_id {
            self.team.update(cx, |team, cx| {
                team.join(group, &detail.file.conversation_id, cx)
            });
        }
        self.detail = Some(detail);
        self.sync_selection(cx);
    }

    /// The team chat knows what the user has picked in the editor.
    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let selection = self.selection();
        self.team
            .update(cx, |team, cx| team.set_selection(selection, cx));
    }

    /// Nothing is picked any more, whatever the editor goes on showing.
    fn drop_selection(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            FileKind::Canvas | FileKind::Slides => self.drop_canvas_selection(),
            FileKind::Song => self.song.unpick(),
            FileKind::Video => self.video.picked = false,
            FileKind::Table => self.drop_table_selection(),
            _ => {}
        }
        self.sync_selection(cx);
        cx.notify();
    }

    /// What the user has picked in the editor, sent along so the team knows what "this" is.
    fn selection(&self) -> Option<Picked> {
        match self.kind {
            FileKind::Canvas | FileKind::Slides => self.canvas_selection(),
            FileKind::Song => self.song.selection_label().map(Picked::from),
            FileKind::Video => self.video.selection(),
            FileKind::Table => self.table_selection(),
            _ => None,
        }
    }

    fn render_editor(
        &mut self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.kind {
            FileKind::Canvas | FileKind::Slides => self.render_canvas(rush, window, cx),
            FileKind::Song => self.render_song(rush, width, cx),
            FileKind::Video => self.render_video(rush, width, window, cx),
            FileKind::Doc | FileKind::Text | FileKind::Table => {
                self.render_document(rush, width, window, cx)
            }
            _ => self.render_viewer(rush, width, window, cx),
        }
    }
}

impl Focusable for FilePage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        // A table takes what is typed as soon as it is open.
        match &self.document.table {
            Some(table) if !table.source => table.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for FilePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        self.width = f32::from(if self.artifact.is_some() {
            window.viewport_size().width
        } else {
            crate::shell::page_width(self.app_state.read(cx), window)
        });
        let panel = self.panel(cx);
        let share = crate::theme::side_panel_share("file-panel", panel.open, window, cx);
        let taken = if panel.docked {
            panel.width * share
        } else {
            0.0
        };
        let header = self.render_header(rush, &panel, window, cx);
        self.marks.clear();
        let editor = self.render_editor(rush, self.width - taken, window, cx);
        let cursors = self.cursor_layer(rush, cx);
        let side = (share > 0.0)
            .then(|| self.render_panel(rush, window, cx))
            .and_then(|side| crate::theme::side_panel(share, px(panel.width), side));
        // The stage is painted above AppKit. Keep its tint off native header controls.
        let backdrop = self.render_backdrop(rush);
        v_flex()
            .id("file-page")
            .key_context("FilePage")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .text_color(rush.text)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.page_key(&event.keystroke, window, cx)
            }))
            .children(backdrop.map(|light| {
                if rush.native_toolbar {
                    div()
                        .absolute()
                        .inset_0()
                        .top(crate::shell::WINDOW_HEADER_HEIGHT)
                        .overflow_hidden()
                        .child(light)
                        .into_any_element()
                } else {
                    light
                }
            }))
            .child(header)
            .children(self.render_notice(rush, cx))
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(editor)
                            .children(cursors),
                    )
                    .when_some(side, |row, side| {
                        if panel.docked {
                            row.child(side)
                        } else {
                            row.child(
                                side.absolute()
                                    .right_0()
                                    .top_0()
                                    .bottom_0()
                                    .occlude()
                                    .shadow(rush.shadow_float()),
                            )
                        }
                    }),
            )
    }
}

impl FilePage {
    /// Keys no focused field took: save, undo, play, step.
    fn page_key(&mut self, keys: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focus.is_focused(window);
        if keys.modifiers.platform && keys.key == "s" {
            self.save_contents(cx);
            cx.stop_propagation();
        } else if self.kind == FileKind::Doc
            && ((keys.key.as_str() == "escape" && self.close_doc_overlays(cx))
                || self.handle_doc_window_hotkey(keys, cx))
        {
            cx.stop_propagation();
        } else if self.kind == FileKind::Video && focused {
            self.video_key(keys, cx);
        } else if self.kind == FileKind::Song && focused {
            self.song_key(keys, cx);
        } else if self.kind.holds_frames() && focused {
            self.canvas_key(keys, cx);
        } else if focused {
            self.viewer_key(keys, window, cx);
        }
    }
}

/// Element ids per page piece, so two lists on one page never collide.
fn piece_id(prefix: &str, ix: impl std::fmt::Display) -> SharedString {
    SharedString::from(format!("{prefix}-{ix}"))
}
