//! A file's own window (RushDino Mock, Space-File-Canvas and Space-File-Song): the title bar
//! with the file's place and who is in it, the editor for its kind, and the file's team chat,
//! where the user sends a prompt and the bots talk it out.

mod canvas;
mod cursors;
mod design;
mod design_inspector;
use design::Panel;
mod song;
mod text;
pub(crate) use text::{markdown_body, markdown_link};
mod vector_paint;
mod video;

use std::future::Future;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder as _, px,
    size,
};
use gpui_component::{Root, TitleBar, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use crate::client::ApiError;
use crate::client::uploads::save_for_viewer;
use crate::models::canvas::CanvasState;
use crate::models::canvas_cursors::CursorBoard;
use crate::models::spaces::{
    FileDetail, FileKind, FileMessageRequest, file_name, file_team, space_relative_path,
};
use crate::models::team_thread::{ThreadMessages, timeline, turn_active};
use crate::models::{AgentSummary, InputRequest};
use crate::shell::{
    TRAFFIC_LIGHTS_CLEARANCE, TRAFFIC_LIGHTS_ORIGIN, WINDOW_HEADER_HEIGHT, window_drag,
    window_drag_tracker,
};
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, RushTheme, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    action_icon,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::{Composer, ComposerEvent, ComposerMessage};
use crate::views::team_feed::{FeedData, FeedHost, FeedState, render_feed};

/// How often an open file rereads its team thread and its contents.
const POLL: Duration = Duration::from_secs(2);
/// The team column's width.
const TEAM_WIDTH: f32 = 340.0;
const CANVAS_INSPECTOR_WIDTH: f32 = 272.0;
const CANVAS_MIN_BOARD_WIDTH: f32 = 440.0;

fn canvas_panels_fit(width: f32, panel: Panel) -> bool {
    let right = match panel {
        Panel::Design => CANVAS_INSPECTOR_WIDTH,
        Panel::Team => TEAM_WIDTH,
    };
    width - canvas::SIDEBAR_WIDTH - right >= CANVAS_MIN_BOARD_WIDTH
}

/// Fixture seam for `capture_ui`: a canvas window shown without a server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use gpui::{App, AppContext as _, Entity, Window};

    use super::FileWindow;
    use crate::models::canvas::CanvasState;
    use crate::models::canvas_cursors::CursorBoard;
    use crate::models::spaces::{FileDetail, FileKind};
    use crate::state::AppState;

    thread_local! {
        static VIDEO_OUTPUT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    }

    pub fn set_next_video_export(path: std::path::PathBuf) {
        VIDEO_OUTPUT.with(|dest| dest.replace(Some(path)));
    }

    pub(super) fn take_video_export() -> Option<std::path::PathBuf> {
        VIDEO_OUTPUT.with(|dest| dest.take())
    }

    pub fn video_window(
        app_state: Entity<AppState>,
        (space_id, path): (&str, &str),
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FileWindow> {
        cx.new(|cx| {
            FileWindow::new(
                app_state,
                space_id.into(),
                path.into(),
                FileKind::Video,
                window,
                cx,
            )
        })
    }

    pub fn song_window(
        app_state: Entity<AppState>,
        (space_id, path): (&str, &str),
        detail: FileDetail,
        song: crate::models::song::Song,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FileWindow> {
        cx.new(|cx| {
            let mut view = FileWindow::new(
                app_state,
                space_id.into(),
                path.into(),
                FileKind::Song,
                window,
                cx,
            );
            view.detail = Some(detail);
            view.song.load_fixture(song);
            view.sync_composer(cx);
            view
        })
    }

    pub fn song_state(
        view: &Entity<FileWindow>,
        cx: &App,
    ) -> (String, Option<crate::models::song::Song>) {
        view.read(cx).song.fixture_state()
    }

    pub fn canvas_state(view: &Entity<FileWindow>, cx: &App) -> CanvasState {
        view.read(cx).canvas.clone()
    }

    pub fn canvas_board_bounds(view: &Entity<FileWindow>, cx: &App) -> gpui::Bounds<gpui::Pixels> {
        view.read(cx).board.scroll.bounds()
    }

    pub fn canvas_panel(view: &Entity<FileWindow>, cx: &App) -> Option<&'static str> {
        let design = &view.read(cx).design;
        design
            .open
            .unwrap_or(!design.narrow)
            .then_some(match design.panel {
                super::Panel::Design => "Design",
                super::Panel::Team => "Team",
            })
    }

    /// Build the same team request as the live send path after a fixture interaction.
    pub fn canvas_request(
        view: &Entity<FileWindow>,
        message: String,
        cx: &App,
    ) -> crate::models::spaces::FileMessageRequest {
        view.read(cx).file_message_request(message)
    }

    /// A window on the canvas at `path` showing `canvas`, the team thread in `detail` and the
    /// bots' `cursors`. With no server connection it reads nothing.
    pub fn canvas_window(
        app_state: Entity<AppState>,
        (space_id, path): (&str, &str),
        detail: FileDetail,
        canvas: CanvasState,
        cursors: CursorBoard,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FileWindow> {
        cx.new(|cx| {
            let mut view = FileWindow::new(
                app_state,
                space_id.to_owned(),
                path.to_owned(),
                FileKind::Canvas,
                window,
                cx,
            );
            view.detail = Some(detail);
            view.board.raster_density = f64::from(window.scale_factor());
            view.design.fixture = true;
            if let Some(detail) = &canvas.detail {
                for entry in detail.pages.iter().flat_map(|p| &p.frames) {
                    let version = entry
                        .modified_at
                        .clone()
                        .unwrap_or_else(|| "fixture".into());
                    view.design
                        .versions
                        .insert(crate::models::canvas::frame_key(entry), version);
                }
            }
            view.canvas = canvas;
            view.draw_next(cx);
            view.cursors = cursors;
            view.draw_next(cx);
            view
        })
    }
}

impl AppState {
    /// Opens a file in its own window, or brings its open window to the front. Kinds no file
    /// window edits (images, PDFs, audio, others) open in the system's app.
    pub fn open_file_window(&mut self, space_id: &str, path: &str, cx: &mut Context<Self>) {
        // Links come from bots: only a path inside the Space opens.
        if !space_relative_path(path) {
            return;
        }
        let kind = self.file_kind(space_id, path);
        if !kind.opens_in_window() {
            self.open_outside(space_id, path, kind, cx);
            return;
        }
        let key = (space_id.to_owned(), path.to_owned());
        let app_state = cx.entity();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.0), px(800.0)),
                cx,
            ))),
            window_min_size: Some(size(px(860.0), px(520.0))),
            app_id: Some(crate::macos_app::APP_BUNDLE_ID.to_owned()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(file_name(path).to_owned().into()),
                traffic_light_position: Some(TRAFFIC_LIGHTS_ORIGIN),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };
        // FileWindow reads AppState during construction. Open after the caller's mutable
        // AppState update finishes, and coalesce requests for the same file in this turn.
        cx.defer(move |cx| {
            let previous = app_state.read(cx).file_windows.get(&key).copied();
            if previous.is_some_and(|handle| {
                handle
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
            }) {
                return;
            }
            let (space_id, path) = key.clone();
            let state = app_state.clone();
            let opened = cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| FileWindow::new(state, space_id, path, kind, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            });
            app_state.update(cx, |state, cx| {
                match opened {
                    Ok(handle) => {
                        state.file_windows.insert(key, handle.into());
                    }
                    Err(err) => {
                        state.file_windows.remove(&key);
                        state.spaces.action_error = Some(format!("Could not open the file: {err}"));
                    }
                }
                cx.notify();
            });
        });
    }

    /// A file no window edits: images, PDFs and audio open in the system's viewer; anything
    /// else (an app, a script, a folder) is only shown in Finder, never run.
    fn open_outside(&mut self, space_id: &str, path: &str, kind: FileKind, cx: &mut Context<Self>) {
        if path.starts_with("@local/") && self.api.as_ref().is_some_and(|a| a.has_link(space_id)) {
            let Some(api) = self.api.clone() else { return };
            match api.local_space_path(space_id, path) {
                Ok(full) if full.is_file() => {
                    let viewable = matches!(
                        kind,
                        FileKind::Image | FileKind::Pdf | FileKind::Audio | FileKind::Footage
                    );
                    let target = if viewable {
                        full.as_path()
                    } else {
                        full.parent().unwrap_or(&full)
                    };
                    if let Err(err) = open::that(target) {
                        self.spaces.action_error = Some(format!("Could not open the file: {err}"));
                        cx.notify();
                    }
                }
                Ok(_) => {
                    self.spaces.action_error = Some("Local file is unavailable.".into());
                    cx.notify();
                }
                Err(err) => {
                    self.spaces.action_error = Some(err.message);
                    cx.notify();
                }
            }
            return;
        }
        if self.server_is_remote() {
            self.open_from_server(space_id, path, kind, cx);
            return;
        }
        let Some(space) = self.spaces.space(space_id) else {
            return;
        };
        let (Ok(root), Ok(full)) = (
            std::fs::canonicalize(&space.path),
            std::fs::canonicalize(std::path::Path::new(&space.path).join(path)),
        ) else {
            return;
        };
        if !full.starts_with(&root) {
            return;
        }
        let viewable = matches!(
            kind,
            FileKind::Image | FileKind::Pdf | FileKind::Audio | FileKind::Footage
        ) && full.is_file();
        let target = if viewable {
            full
        } else {
            full.parent().map_or(root, std::path::Path::to_path_buf)
        };
        let _ = open::that(target);
    }

    /// A file on a server elsewhere: images, PDFs and audio come down to a temporary copy that
    /// opens in this computer's viewer; nothing else is fetched or run.
    fn open_from_server(
        &mut self,
        space_id: &str,
        path: &str,
        kind: FileKind,
        cx: &mut Context<Self>,
    ) {
        if !matches!(kind, FileKind::Image | FileKind::Pdf | FileKind::Audio) {
            self.spaces.action_error = Some(format!(
                "{} is on the server. Only images, PDFs and audio open on this computer.",
                file_name(path)
            ));
            cx.notify();
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let (space_id, path) = (space_id.to_owned(), path.to_owned());
        self.spawn_tokio(
            cx,
            async move {
                let bytes = api.download_space_file(&space_id, &path).await?;
                tokio::task::spawn_blocking(move || save_for_viewer(&space_id, &path, &bytes))
                    .await
                    .map_err(|err| ApiError::new(err.to_string(), None, None))?
                    .map_err(|err| ApiError::new(err.to_string(), None, None))
            },
            |state, result, cx| {
                match result {
                    Ok(copy) => {
                        if let Err(err) = open::that(&copy) {
                            state.spaces.action_error =
                                Some(format!("Could not open the file: {err}"));
                        }
                    }
                    Err(err) => {
                        state.spaces.action_error =
                            Some(format!("Could not download the file: {}", err.message));
                    }
                }
                cx.notify();
            },
        );
    }

    /// A path's kind as its Space's tree lists it, else by its extension.
    fn file_kind(&self, space_id: &str, path: &str) -> FileKind {
        self.spaces
            .trees
            .get(space_id)
            .and_then(|tree| tree.ready())
            .and_then(|tree| tree.entries.iter().find(|e| e.path == path))
            .map_or_else(|| FileKind::from_name(path), |e| e.kind)
    }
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

pub struct FileWindow {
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
    design: design::DesignState,
    inspector: design_inspector::Inspector,
    /// The bots' cursors on a canvas.
    cursors: CursorBoard,
    song: song::SongState,
    video: video::VideoState,
    text: text::TextState,
    focus: FocusHandle,
    window_handle: gpui::AnyWindowHandle,
    /// The server connection the window opened on.
    connection: Option<crate::state::ServerIdentity>,
    /// The user chose to close without saving, or the save before closing landed.
    close_confirmed: bool,
    /// Close the window once the pending save lands.
    close_after_save: bool,
    _poll: Task<()>,
    /// Asks where the bots are, on a canvas only.
    _cursor_poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl FileWindow {
    fn new(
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
                "Ask the team, @ to tag…"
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
        let text = text::TextState::new(kind, window, cx);
        let text_sub = text.subscribe(window, cx);
        let handle = window.window_handle();
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                // A window whose Space was removed, or whose server was switched, closes.
                let Ok(orphaned) = this.update(cx, |this, cx| {
                    let orphaned = this.orphaned(cx);
                    if !orphaned {
                        this.refresh(cx);
                    }
                    orphaned
                }) else {
                    break;
                };
                if orphaned {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    break;
                }
            }
        });
        Self::guard_close(window, cx);
        let key = (space_id.clone(), path.clone());
        let release = cx.on_release(move |this: &mut Self, cx: &mut App| {
            let key = key.clone();
            this.app_state.update(cx, |state, _| {
                state.file_windows.remove(&key);
            });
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
            design: design::DesignState::default(),
            inspector: design_inspector::Inspector::new(kind, window, cx),
            cursors: CursorBoard::default(),
            song: song::SongState::default(),
            video: video::VideoState::new(kind, window, cx),
            text,
            focus: cx.focus_handle(),
            window_handle: window.window_handle(),
            connection,
            close_confirmed: false,
            close_after_save: false,
            _poll: poll,
            _cursor_poll: (kind == FileKind::Canvas).then(|| Self::poll_cursors(cx)),
            _subscriptions: vec![composer_sub, release],
        };
        this._subscriptions.extend(text_sub);
        this.open(cx);
        this.load_contents(cx);
        this
    }

    /// The Space is gone from a loaded list, or the app now talks to another server.
    fn orphaned(&self, cx: &App) -> bool {
        let state = self.app_state.read(cx);
        state.server_identity() != self.connection
            || (state.spaces.loaded
                && state.spaces.list_error.is_none()
                && state.spaces.space(&self.space_id).is_none())
    }

    /// Closing with unsaved text asks first: save, don't save, or cancel.
    fn guard_close(window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(this) = weak.upgrade() else {
                return true;
            };
            let unsaved = {
                let view = this.read(cx);
                !view.close_confirmed
                    && !view.orphaned(cx)
                    && (view.text.dirty(cx)
                        || view.song.dirty()
                        || view.video.dirty
                        || view.design.dirty())
            };
            if !unsaved {
                return true;
            }
            if this.read(cx).song.has_conflict()
                || this.read(cx).video.conflict
                || this.read(cx).design.conflict()
            {
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Discard the local draft?",
                    Some("Keep editing to export a draft copy."),
                    &["Keep editing", "Discard draft"],
                    cx,
                );
                let weak = this.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        if let Ok(1) = answer.await {
                            let _ = cx.update(|window, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |view, _| view.close_confirmed = true);
                                }
                                window.remove_window();
                            });
                        }
                    })
                    .detach();
                return false;
            }
            let name = file_name(&this.read(cx).path).to_owned();
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                &format!("Save changes to {name}?"),
                Some("Your changes are lost if you don't save them."),
                &["Save", "Don't save", "Cancel"],
                cx,
            );
            let weak = this.downgrade();
            window
                .spawn(cx, async move |cx| {
                    let Ok(choice) = answer.await else { return };
                    let _ = cx.update(|window, cx| {
                        let Some(this) = weak.upgrade() else { return };
                        match choice {
                            0 => this.update(cx, |this, cx| {
                                this.close_after_save = true;
                                if this.kind == FileKind::Song {
                                    this.save_song(cx);
                                } else if this.kind == FileKind::Video {
                                    this.save_video(cx);
                                } else if this.kind == FileKind::Canvas {
                                    this.save_canvas(cx);
                                } else {
                                    this.save_text(window, cx);
                                }
                            }),
                            1 => {
                                this.update(cx, |this, _| this.close_confirmed = true);
                                window.remove_window();
                            }
                            _ => {}
                        }
                    });
                })
                .detach();
            false
        });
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
            FileKind::Doc | FileKind::Code | FileKind::Text => self.load_text(cx),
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
            selection: if self.path.starts_with("@local/") {
                None
            } else if self.kind == FileKind::Canvas {
                self.design_selection_context()
            } else {
                self.selection_label()
            },
        }
    }

    /// Stage attachment bytes before handing delivery to the shared worker.
    fn send_composed(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        let request_id = message.request_id.clone();
        if message.attachments.is_empty() {
            self.send(message.into_text(), request_id, cx);
            return;
        }
        if self.song.dirty() || self.video.dirty || self.design.dirty() {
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
        if self.song.dirty() || self.video.dirty || self.design.dirty() {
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

    fn reveal(&self, cx: &App) {
        if let Some(space) = self.app_state.read(cx).spaces.space(&self.space_id) {
            // The folder holding the file, never the file itself: opening it could run it.
            let full = std::path::Path::new(&space.path).join(&self.path);
            let _ = open::that(full.parent().unwrap_or(&full));
        }
    }

    fn agents(&self, cx: &App) -> Vec<AgentSummary> {
        self.app_state.read(cx).agents.clone()
    }

    fn render_title_bar(
        &self,
        rush: RushTheme,
        team_open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let space_name = state
            .spaces
            .space(&self.space_id)
            .map_or_else(String::new, |s| s.name.clone());
        let here: Vec<String> = state
            .spaces
            .presence
            .get(&self.space_id)
            .map(|list| {
                list.iter()
                    .filter(|p| p.path.as_deref() == Some(self.path.as_str()))
                    .map(|p| p.bot_id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let agents = state.agents.clone();
        let avatars = here.iter().take(4).map(|id| {
            div()
                .ml(px(-6.0))
                .child(render_bot_avatar(
                    agents.iter().find(|a| &a.id == id),
                    id,
                    24.0,
                    cx,
                ))
                .into_any_element()
        });
        window_drag(h_flex().id("file-title-bar"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(TRAFFIC_LIGHTS_CLEARANCE)
            .pr_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(rush.hair)
            .bg(rush.chrome)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .when(!space_name.is_empty(), |row| {
                        row.child(
                            div()
                                .flex_grow_0()
                                .flex_shrink_1()
                                .min_w_0()
                                .when(self.kind == FileKind::Canvas, |name| name.max_w(px(160.0)))
                                .truncate()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child(space_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child("/"),
                        )
                    })
                    .child(
                        div()
                            .flex_grow_0()
                            .flex_shrink_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(file_name(&self.path).to_owned()),
                    )
                    .when(self.kind != FileKind::Canvas, |row| {
                        row.child(
                            h_flex()
                                .flex_shrink_0()
                                .h(px(20.0))
                                .px(px(7.0))
                                .items_center()
                                .rounded(RADIUS_SM)
                                .bg(rush.item)
                                .type_size(TYPE_EYEBROW)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text_muted)
                                .child(self.kind.label()),
                        )
                    }),
            )
            .child(h_flex().flex_shrink_0().pl(px(6.0)).children(avatars))
            .when(self.kind == FileKind::Canvas, |row| {
                row.children(
                    [
                        (
                            Panel::Design,
                            KitIcon::SlidersHorizontal,
                            "properties",
                            "canvas-properties",
                        ),
                        (
                            Panel::Team,
                            KitIcon::MessagesSquare,
                            "team chat",
                            "canvas-team",
                        ),
                    ]
                    .map(|(panel, icon, name, id)| {
                        let selected = team_open && self.design.panel == panel;
                        let label = format!("{} {name}", if selected { "Hide" } else { "Show" });
                        action_icon(id, icon, label)
                            .toggled(selected)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.design.open = Some(!selected);
                                this.design.panel = panel;
                                if !selected
                                    && !canvas_panels_fit(
                                        f32::from(window.viewport_size().width),
                                        panel,
                                    )
                                {
                                    this.board.layers_open = Some(false);
                                }
                                cx.notify();
                            }))
                    }),
                )
            })
            .when(self.kind == FileKind::Video, |row| {
                row.child(
                    action_icon("video-team", KitIcon::MessagesSquare, "Toggle video chat")
                        .toggled(team_open)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.video.team_open = !team_open;
                            cx.notify();
                        })),
                )
            })
            .when(self.kind == FileKind::Song, |row| {
                row.child(
                    action_icon(
                        "song-team",
                        KitIcon::MessagesSquare,
                        if team_open {
                            "Hide song chat"
                        } else {
                            "Show song chat"
                        },
                    )
                    .toggled(team_open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.song.team_open = Some(!team_open);
                        cx.notify();
                    })),
                )
            })
            .when(!self.app_state.read(cx).server_is_remote(), |row| {
                row.child(
                    action_icon("file-reveal", KitIcon::FolderOpen, "Open in Finder")
                        .on_click(cx.listener(|this, _, _, cx| this.reveal(cx))),
                )
            })
            .into_any_element()
    }

    fn render_team(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agents = self.agents(cx);
        let team = self.detail.as_ref().map(file_team).unwrap_or_default();
        let chat = self.thread.chat();
        let posts = self
            .detail
            .as_ref()
            .map(|d| d.team_messages.clone())
            .unwrap_or_default();
        let entries = timeline(&chat, &posts);
        let requests: Vec<InputRequest> = self
            .thread
            .state
            .as_ref()
            .map(|s| s.pending_input_requests.clone())
            .unwrap_or_default();
        self.client_request_state.retain(
            self.app_state.read(cx).connection_generation,
            self.thread
                .state
                .as_ref()
                .map(|_| self.thread.conversation_id.as_str()),
            &requests,
        );
        let data = FeedData {
            id: "file-team",
            entries,
            agents: agents.clone(),
            tasks: self
                .detail
                .as_ref()
                .map(|d| d.tasks.clone())
                .unwrap_or_default(),
            requests,
            working: self.working(),
            loaded: self.detail.is_some(),
            empty: if self.kind == FileKind::Song {
                "Select a note, lyric or section and ask the team to change it.".to_owned()
            } else {
                format!(
                    "Ask the team to change this file. {} brings in the bots it needs.",
                    crate::models::agent_display_name("main", &agents)
                )
            },
        };
        let feed = render_feed(self, data, rush, window, cx);
        let avatars = team.iter().take(4).map(|id| {
            div()
                .ml(px(-6.0))
                .child(render_bot_avatar(
                    agents.iter().find(|a| &a.id == id),
                    id,
                    20.0,
                    cx,
                ))
                .into_any_element()
        });
        v_flex()
            .w(px(TEAM_WIDTH))
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .gap_1p5()
                    .items_center()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Team"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child(format!("· {}", file_name(&self.path))),
                    )
                    .child(h_flex().pl(px(6.0)).children(avatars)),
            )
            .when_some(
                self.detail.as_ref().and_then(|d| d.pending_check.clone()),
                |panel, check| {
                    panel.child(
                        h_flex()
                            .px_3()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(check.label()),
                            )
                            .child(
                                crate::theme::ghost_button("cancel-local-check")
                                    .label("Cancel")
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            let Some(api) = this.api(cx) else {
                                                return;
                                            };
                                            let (space, job) =
                                                (this.space_id.clone(), check.id.clone());
                                            spawn_api(
                                                &this.app_state,
                                                cx,
                                                async move {
                                                    api.cancel_local_check(&space, &job).await
                                                },
                                                |this, result, cx| match result {
                                                    Ok(_) => this.refresh(cx),
                                                    Err(err) => this.error = Some(err.message),
                                                },
                                            );
                                        }),
                                    ),
                            ),
                    )
                },
            )
            .child(div().flex_1().min_h_0().child(feed))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px_3()
                    .pt_2()
                    .pb_3()
                    .gap_1p5()
                    .when_some(self.error.clone(), |this, error| {
                        this.child(
                            div()
                                .px_1()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(error),
                        )
                    })
                    .child(self.composer.clone()),
            )
            .into_any_element()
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
            _ => self.render_text(rush, window, cx),
        }
    }
}

impl FeedHost for FileWindow {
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

impl Focusable for FileWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let narrow = matches!(
            self.kind,
            FileKind::Song | FileKind::Video | FileKind::Canvas
        ) && window.viewport_size().width < px(1040.0);
        self.design.narrow = narrow;
        let team_open = match self.kind {
            FileKind::Song => self.song.team_open.unwrap_or(!narrow),
            FileKind::Video => self.video.team_open,
            FileKind::Canvas => self.design.open.unwrap_or(!narrow),
            _ => true,
        };
        let title = self.render_title_bar(rush, team_open, cx);
        let window_width: f32 = window.viewport_size().width.into();
        let docked = self.kind == FileKind::Canvas || !narrow;
        let panel_width = if self.kind == FileKind::Canvas && self.design.panel == Panel::Design {
            CANVAS_INSPECTOR_WIDTH
        } else {
            TEAM_WIDTH
        };
        let editor_width = window_width
            - if team_open && docked {
                panel_width
            } else {
                0.0
            };
        let editor = self.render_editor(rush, editor_width, window, cx);
        let team = team_open.then(|| {
            if self.kind == FileKind::Canvas && self.design.panel == Panel::Design {
                div()
                    .w(px(CANVAS_INSPECTOR_WIDTH))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(rush.hair)
                    .bg(rush.canvas)
                    .child(self.render_canvas_inspector(rush, window, cx))
                    .into_any_element()
            } else {
                self.render_team(rush, window, cx)
            }
        });
        v_flex()
            .id("file-window")
            .key_context("FileWindow")
            .track_focus(&self.focus)
            .size_full()
            .bg(rush.canvas)
            .text_color(rush.text)
            .font_family(crate::fonts::UI_FONT_FAMILY)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.modifiers.platform && keys.key == "s" {
                    match this.kind {
                        FileKind::Song => this.save_song(cx),
                        FileKind::Video => this.save_video(cx),
                        FileKind::Canvas => this.save_canvas(cx),
                        _ => this.save_text(window, cx),
                    }
                    cx.stop_propagation();
                } else if this.kind == FileKind::Video && this.focus.is_focused(window) {
                    this.video_key(keys, cx);
                } else if this.kind == FileKind::Canvas
                    && this.focus.is_focused(window)
                    && keys.modifiers.platform
                    && keys.key == "z"
                {
                    this.canvas_undo(keys.modifiers.shift, cx);
                    cx.stop_propagation();
                }
            }))
            .child(title)
            .children(self.design_notice(rush, cx))
            .child(
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().h_full().child(editor))
                    .when_some(team, |row, team| {
                        if narrow && matches!(self.kind, FileKind::Song | FileKind::Video) {
                            row.child(
                                div()
                                    .absolute()
                                    .right_0()
                                    .top_0()
                                    .bottom_0()
                                    .occlude()
                                    .shadow(rush.shadow_float())
                                    .child(team),
                            )
                        } else {
                            row.child(team)
                        }
                    }),
            )
            .child(window_drag_tracker())
    }
}

/// Element ids per window piece, so two lists in one window never collide.
fn piece_id(prefix: &str, ix: impl std::fmt::Display) -> SharedString {
    SharedString::from(format!("{prefix}-{ix}"))
}

impl crate::views::chat::client_request::ClientRequestHost for FileWindow {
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
            && matches_file_client_request(request, &self.thread.conversation_id, &self.space_id)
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

fn matches_file_client_request(request: &InputRequest, conversation: &str, space: &str) -> bool {
    request.conversation_id.as_deref() == Some(conversation)
        && match &request.computer {
            Some(crate::client::computer::ClientTask::Codex {
                space: Some(id), ..
            }) => id == space,
            _ => true,
        }
}

#[cfg(test)]
mod client_request_tests {
    use super::*;

    #[test]
    fn file_request_requires_its_conversation_and_attached_space() {
        let request: InputRequest = serde_json::from_value(serde_json::json!({
            "requestId": "request", "conversationId": "thread",
            "payload": {"spec": {"title": "Task", "fields": []}},
            "computer": {"kind": "codex", "task": "read", "timeout_seconds": 30, "space": "space-a"}
        }))
        .unwrap();
        assert!(matches_file_client_request(&request, "thread", "space-a"));
        assert!(!matches_file_client_request(&request, "other", "space-a"));
        assert!(!matches_file_client_request(&request, "thread", "space-b"));
    }
}
