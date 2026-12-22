//! A file as a page of My Space: one header with the file's place, its edits and what can be
//! done with it; the editor or the viewer for its kind; and the file's team chat at the side,
//! where the user sends a prompt and the bots talk it out.

mod buffer;
mod canvas;
pub mod document;
mod header;
mod leave;
mod open;
mod playback;
mod song;
mod team;
mod video;
mod viewer;

pub use leave::{Leave, LeaveNow};
pub use open::{FilePlace, FileRequest};

use std::future::Future;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use crate::models::InputRequest;
use crate::models::canvas::CanvasState;
use crate::models::canvas::cursors::CursorBoard;
use crate::models::spaces::{FileDetail, FileKind, FileMessageRequest, file_name};
use crate::models::team_thread::{ThreadMessages, turn_active};
use crate::state::AppState;
use crate::theme::{ActiveRushTheme as _, RushTheme};
use crate::views::composer::{Composer, ComposerEvent, ComposerMessage};
use crate::views::team_feed::{FeedHost, FeedState};

/// How often an open file rereads its team thread and its contents.
const POLL: Duration = Duration::from_secs(2);

/// Fixture seam for `capture_ui`: fills a page opened without a server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use gpui::{App, AppContext as _, Context, Entity, Window};

    use super::{AppState, FileKind, FilePage, FileRequest};
    use crate::models::canvas::CanvasState;
    use crate::models::canvas::cursors::CursorBoard;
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
            view.sync_composer(cx);
            cx.notify();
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

    /// Shows the team chat, or hides it.
    pub fn show_panel(view: &Entity<FilePage>, open: bool, cx: &mut App) {
        let app_state = view.read(cx).app_state.clone();
        app_state.update(cx, |state, cx| {
            state.file_panel = open;
            cx.notify();
        });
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

/// If `path` names a `*.canvas` bundle or a child inside one (`Deck.canvas/Home/hero.svg`),
/// returns the bundle root path.
pub(crate) fn canvas_root(path: &str) -> Option<&str> {
    let mut end = 0;
    for segment in path.split('/') {
        let next = end + segment.len();
        let lower = segment.to_ascii_lowercase();
        if lower.ends_with(".canvas") && lower != ".canvas" {
            return Some(&path[..next]);
        }
        end = next + 1;
    }
    None
}

pub(crate) fn reload_open_page(page: gpui::WeakEntity<FilePage>, cx: &mut App) {
    let _ = page.update(cx, |this, cx| {
        if this.detached_reason.is_none() {
            this.load_contents(cx);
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
    app_state: Entity<AppState>,
    space_id: String,
    path: String,
    kind: FileKind,
    detail: Option<FileDetail>,
    thread: ThreadMessages,
    /// The last error from the team thread or a send, shown over the chat box.
    error: Option<String>,
    sending: bool,
    feed: FeedState,
    client_request_state: crate::views::chat::client_request::ClientRequestState,
    composer: Entity<Composer>,
    canvas: CanvasState,
    board: canvas::BoardState,
    canvas_editor: canvas::CanvasEditorState,
    inspector: canvas::Inspector,
    /// Incremented whenever the page retargets to a new path; every async callback checks this.
    path_epoch: u64,
    /// Set when an open file with unsaved edits becomes orphaned or changes kind on rename.
    detached_reason: Option<String>,
    /// The bots' cursors on a canvas.
    cursors: CursorBoard,
    cursor_poll: canvas::CursorPollState,
    song: song::SongState,
    video: video::VideoState,
    document: document::DocumentState,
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
    /// Asks where the bots are, on a canvas only.
    _cursor_poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl FilePage {
    pub fn new(
        app_state: Entity<AppState>,
        space_id: String,
        path: String,
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let connection = app_state.read(cx).server_identity();
        let scope = app_state.read(cx).file_draft_scope(&space_id, &path);
        let composer = cx.new(|cx| {
            let prompt = if kind == FileKind::Song {
                "Ask the team about this song…"
            } else {
                "Ask the team…"
            };
            let mut composer =
                Composer::new(app_state.clone(), "file-composer", prompt, window, cx)
                    .hold_until_sent();
            composer.set_draft_scope(scope, window, cx);
            composer
        });
        let composer_sub = cx.subscribe(
            &composer,
            |this, _, event: &ComposerEvent, cx| match event {
                ComposerEvent::Send(message) => this.send_composed(message.clone(), cx),
                ComposerEvent::Stop => this.stop(cx),
            },
        );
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
            app_state,
            space_id,
            path,
            kind,
            detail: None,
            thread: ThreadMessages::default(),
            error: None,
            sending: false,
            feed: FeedState::default(),
            client_request_state: Default::default(),
            composer,
            canvas: CanvasState::default(),
            board: canvas::BoardState::default(),
            canvas_editor: canvas::CanvasEditorState::default(),
            inspector: canvas::Inspector::new(kind, window, cx),
            path_epoch: 0,
            detached_reason: None,
            cursors: CursorBoard::default(),
            cursor_poll: canvas::CursorPollState::default(),
            song: song::SongState::default(),
            video: video::VideoState::new(kind, window, cx),
            document,
            viewer: viewer::ViewerState::default(),
            focus: cx.focus_handle(),
            width: 0.0,
            window_handle: window.window_handle(),
            connection,
            leaving: None,
            asking: false,
            _poll: poll,
            _cursor_poll: (kind == FileKind::Canvas).then(|| Self::poll_cursors(cx)),
            _subscriptions: vec![composer_sub],
        };
        this._subscriptions.extend(document_sub);
        let weak = cx.entity().downgrade();
        this.app_state.update(cx, |state, _| {
            state.open_file_page = Some(weak);
        });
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
        this.open(cx);
        this.load_contents(cx);
        this
    }

    fn api(&self, cx: &App) -> Option<std::sync::Arc<crate::client::ApiClient>> {
        self.app_state.read(cx).api.clone()
    }

    /// Joins the file's team thread (the server makes it on first open).
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_open_file(&id, &path).await },
            |this, result, cx| match result {
                Ok(detail) => this.apply_detail(detail, cx),
                Err(err) => this.error = Some(err.message),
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
                        this.apply_detail(detail, cx);
                    }
                },
            );
        }
        self.load_contents(cx);
    }

    fn load_contents(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            FileKind::Canvas => self.load_canvas(cx),
            FileKind::Song => self.load_song(cx),
            FileKind::Video => self.load_video(cx),
            FileKind::Doc | FileKind::Text => self.load_document(cx),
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
        self.sending = false;
        self.path = new_path.clone();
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
        let scope = self
            .app_state
            .read(cx)
            .file_draft_scope(&self.space_id, &self.path);
        let space_id = self.space_id.clone();
        self.app_state.update(cx, |state, cx| {
            if let Some(place) = state.file_page.as_mut() {
                place.path = self.path.clone();
            }
            state.load_space_tree(&space_id, cx);
        });
        self.composer.update(cx, |composer, cx| {
            composer.set_draft_scope(scope, window, cx);
        });
        if self.kind == FileKind::Canvas {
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
                FileKind::Doc | FileKind::Text => {
                    let clean = !self.document.dirty(cx);
                    let mdx_changed = old_is_mdx != new_is_mdx;
                    self.document.reset_for_retarget(
                        mdx_changed || clean,
                        clean,
                        mdx_changed && !new_is_mdx,
                    );
                }
                FileKind::Song => self.song.reset_for_retarget(),
                FileKind::Video => self.video.reset_for_retarget(),
                _ => {}
            }
        }
        self.detached_reason = None;
        self.detail = None;
        self.error = None;
        self.open(cx);
        self.load_contents(cx);
        cx.notify();
    }

    fn detach(&mut self, reason: String, cx: &mut Context<Self>) {
        self.detached_reason = Some(reason);
        self.sync_composer(cx);
        cx.notify();
    }

    /// The page left the screen while the app shows another section: sound and pictures stop,
    /// edits stay.
    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        self.song.stop();
        self.video.pause();
        self.viewer.pause();
        cx.notify();
    }

    fn save_contents(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            FileKind::Song => self.save_song(cx),
            FileKind::Video => self.save_video(cx),
            FileKind::Canvas => self.save_canvas(cx),
            FileKind::Doc | FileKind::Text => self.save_document(cx),
            _ => {}
        }
    }

    fn apply_detail(&mut self, detail: FileDetail, cx: &mut Context<Self>) {
        if self.thread.conversation_id != detail.file.conversation_id {
            self.thread = ThreadMessages::new(&detail.file.conversation_id);
        }
        self.detail = Some(detail);
        self.load_thread(cx);
        self.sync_composer(cx);
    }

    fn load_thread(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        if self.thread.conversation_id.is_empty() {
            return;
        }
        let conversation_id = self.thread.conversation_id.clone();
        let cursor = self.thread.cursor.clone();
        let wanted = conversation_id.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.conversation_updates(&conversation_id, cursor.as_deref())
                    .await
            },
            move |this, result, cx| {
                if this.thread.conversation_id != wanted {
                    return;
                }
                match result {
                    Ok(updates) => this.thread.apply(updates),
                    Err(err) if err.is_resync_required() => this.thread.cursor = None,
                    Err(err) => this.error = Some(err.message),
                }
                this.sync_composer(cx);
            },
        );
    }

    fn working(&self) -> bool {
        let fallback = self
            .detail
            .as_ref()
            .and_then(|d| d.active_run.as_ref())
            .map(|run| run.state.as_str());
        turn_active(self.thread.state.as_ref(), fallback)
    }

    fn run_id(&self) -> Option<String> {
        if !self.working() {
            return None;
        }
        self.thread
            .state
            .as_ref()
            .and_then(|s| s.active_run.as_ref().map(|r| r.id.clone()))
            .or_else(|| {
                self.detail
                    .as_ref()
                    .and_then(|d| d.active_run.as_ref())
                    .map(|r| r.id.clone())
            })
    }

    /// The chat box shows Stop and who is at work while the team's turn runs.
    fn sync_composer(&mut self, cx: &mut Context<Self>) {
        let working = self.working();
        let label = working.then(|| self.working_label(cx)).flatten();
        let selection = self.selection_label();
        self.composer.update(cx, |composer, cx| {
            composer.set_working(working, label, cx);
            composer.set_selection(selection, cx);
        });
    }

    fn working_label(&self, cx: &App) -> Option<String> {
        let state = self.app_state.read(cx);
        let here = state.spaces.presence.get(&self.space_id)?;
        let bot = here
            .iter()
            .find(|p| p.path.as_deref() == Some(self.path.as_str()))?;
        Some(format!(
            "{} is editing {}",
            bot.bot_name,
            file_name(&self.path)
        ))
    }

    /// What the user has picked in the editor, sent along so the team knows what "this" is.
    fn selection_label(&self) -> Option<String> {
        match self.kind {
            FileKind::Canvas => self.canvas.selection_label(),
            FileKind::Song => self.song.selection_label(),
            FileKind::Video => self.video.selection_label(),
            _ => None,
        }
    }

    fn file_message_request(&self, message: String) -> FileMessageRequest {
        FileMessageRequest {
            path: self.path.clone(),
            message,
            selection: None,
        }
    }

    /// Stage attachment bytes before handing delivery to the shared worker.
    fn send_composed(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        let request_id = message.request_id.clone();
        if message.attachments.is_empty() {
            self.send(message.into_text(), request_id, cx);
            return;
        }
        if self.song.dirty() || self.video.dirty() || self.canvas_editor.dirty() {
            self.error = Some("Save your edits before sending them to the team.".into());
            self.finish_composer(request_id, false, cx);
            return;
        }
        if self.thread.conversation_id.is_empty() {
            self.error = Some("The file chat is still loading. Try again.".into());
            self.finish_composer(request_id, false, cx);
            return;
        }
        let target = crate::client::source_drafts::DraftTarget::Space {
            space_id: self.space_id.clone(),
            path: self.path.clone(),
            conversation: self.thread.conversation_id.clone(),
            run_id: self.run_id(),
            selection: self.file_message_request(String::new()).selection,
        };
        let composer = self.composer.clone();
        let handle = self.window_handle;
        self.app_state.update(cx, |state, cx| {
            state.stage_attachment_draft(
                message,
                target,
                move |_, ok, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            composer.update(cx, |composer, cx| {
                                composer.finish_send_for(&request_id, ok, window, cx)
                            });
                        });
                    });
                },
                cx,
            );
        });
    }

    fn send(&mut self, message: String, request_id: String, cx: &mut Context<Self>) {
        if self.song.dirty() || self.video.dirty() || self.canvas_editor.dirty() {
            self.error = Some("Save your edits before sending them to the team.".into());
            self.finish_composer(request_id, false, cx);
            return;
        }
        let Some(api) = self.api(cx).filter(|_| !self.sending) else {
            self.finish_composer(request_id, false, cx);
            return;
        };
        self.sending = true;
        self.error = None;
        let request = self.file_message_request(message);
        let id = self.space_id.clone();
        let run_id = self.run_id();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_file_message(&id, request, run_id.as_deref())
                    .await
            },
            move |this, result, cx| {
                this.sending = false;
                let ok = result.is_ok();
                match result {
                    Ok(_) => this.refresh(cx),
                    Err(err) => this.error = Some(format!("Could not send: {}", err.message)),
                }
                this.finish_composer(request_id, ok, cx);
            },
        );
    }

    /// Tells the chat box whether its held message reached the server.
    /// Deferred, since a send can fail while the window is still handling the chat box's event.
    fn finish_composer(&mut self, request_id: String, ok: bool, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                composer.update(cx, |composer, cx| {
                    composer.finish_send_for(&request_id, ok, window, cx)
                });
            });
        });
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(run_id)) = (self.api(cx), self.run_id()) else {
            return;
        };
        spawn_api(
            &self.app_state,
            cx,
            async move { api.abort_run(&run_id).await },
            |this, result, cx| match result {
                Ok(_) => this.refresh(cx),
                Err(err) => this.error = Some(err.message),
            },
        );
    }

    fn render_editor(
        &mut self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.kind {
            FileKind::Canvas => self.render_canvas(rush, window, cx),
            FileKind::Song => self.render_song(rush, width, cx),
            FileKind::Video => self.render_video(rush, width, window, cx),
            FileKind::Doc | FileKind::Text => self.render_document(rush, width, cx),
            _ => self.render_viewer(rush, width, window, cx),
        }
    }
}

impl FeedHost for FilePage {
    fn feed_state(&mut self) -> &mut FeedState {
        &mut self.feed
    }

    fn answer(&mut self, request_id: String, values: Option<Value>, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        spawn_api(
            &self.app_state,
            cx,
            async move { api.answer_chat_input(&request_id, values).await },
            |this, result, cx| match result {
                Ok(_) => this.load_thread(cx),
                Err(err) => this.error = Some(err.message),
            },
        );
    }
}

impl Focusable for FilePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FilePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        self.width = f32::from(crate::shell::page_width(self.app_state.read(cx), window));
        let panel = self.panel(cx);
        let share = crate::theme::side_panel_share("file-panel", panel.open, window, cx);
        let taken = if panel.docked {
            panel.width * share
        } else {
            0.0
        };
        let header = self.render_header(rush, &panel, window, cx);
        let editor = self.render_editor(rush, self.width - taken, window, cx);
        let side = (share > 0.0)
            .then(|| self.render_panel(rush, window, cx))
            .and_then(|side| crate::theme::side_panel(share, px(panel.width), side));
        // A viewer's stage runs to the page's edges, under the header and the panel's shadow.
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
            .children(backdrop)
            .child(header)
            .children(self.render_notice(rush, cx))
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().h_full().child(editor))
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
        } else if self.kind == FileKind::Canvas
            && focused
            && keys.modifiers.platform
            && keys.key == "z"
        {
            self.canvas_undo(keys.modifiers.shift, cx);
            cx.stop_propagation();
        } else if focused {
            self.viewer_key(keys, window, cx);
        }
    }
}

/// Element ids per page piece, so two lists on one page never collide.
fn piece_id(prefix: &str, ix: impl std::fmt::Display) -> SharedString {
    SharedString::from(format!("{prefix}-{ix}"))
}

impl crate::views::chat::client_request::ClientRequestHost for FilePage {
    fn client_request_app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
    fn client_request_state(&self) -> &crate::views::chat::client_request::ClientRequestState {
        &self.client_request_state
    }
    fn client_request_state_mut(
        &mut self,
    ) -> &mut crate::views::chat::client_request::ClientRequestState {
        &mut self.client_request_state
    }
    fn client_request_present(&self, request: &InputRequest, cx: &App) -> bool {
        !self.orphaned(cx)
            && matches_file_client_request(request, &self.thread.conversation_id)
            && self
                .thread
                .state
                .as_ref()
                .is_some_and(|s| s.pending_input_requests.contains(request))
    }
    fn client_request_sent(&mut self, cx: &mut Context<Self>) {
        self.load_thread(cx);
    }
}

fn matches_file_client_request(request: &InputRequest, conversation: &str) -> bool {
    request.conversation_id.as_deref() == Some(conversation)
        && matches!(
            request.computer,
            Some(crate::client::computer::ClientTask::Read { .. })
        )
}

#[cfg(test)]
mod client_request_tests {
    use super::*;
    use crate::client::computer::ClientTask;

    #[test]
    fn file_chat_only_accepts_file_reads_for_its_own_conversation() {
        let mut request: InputRequest = serde_json::from_value(serde_json::json!({
            "requestId": "request", "conversationId": "thread",
            "payload": {"spec": {"title": "Task", "fields": []}},
            "computer": {"kind": "codex", "task": "read", "timeout_seconds": 30}
        }))
        .unwrap();
        assert!(!matches_file_client_request(&request, "thread"));
        request.computer = Some(ClientTask::Capabilities);
        assert!(!matches_file_client_request(&request, "thread"));
        request.computer = Some(ClientTask::Read {
            path: "notes.txt".into(),
            offset: 0,
            limit: 1,
        });
        assert!(matches_file_client_request(&request, "thread"));
        assert!(!matches_file_client_request(&request, "other"));
    }
}
