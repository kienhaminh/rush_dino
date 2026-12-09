//! A file's own window (RushDino Mock, Space-File-Canvas and Space-File-Song): the title bar
//! with the file's place and who is in it, the editor for its kind, and the file's team chat,
//! where the user sends a prompt and the bots talk it out.

mod canvas;
mod cursors;
mod song;
mod text;

use std::future::Future;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder as _, px,
    size,
};
use gpui_component::{Icon, Root, TitleBar, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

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
use crate::theme::{
    ActiveRushTheme as _, RADIUS_CONTROL_SM, RushTheme, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::{Composer, ComposerEvent};
use crate::views::team_feed::{FeedData, FeedHost, FeedState, render_feed};

/// How often an open file rereads its team thread and its contents.
const POLL: Duration = Duration::from_secs(2);
/// The team column's width.
const TEAM_WIDTH: f32 = 340.0;

/// Fixture seam for `capture_ui`: a canvas window shown without a server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use gpui::{App, AppContext as _, Entity, Window};

    use super::FileWindow;
    use crate::models::canvas::CanvasState;
    use crate::models::canvas_cursors::CursorBoard;
    use crate::models::spaces::{FileDetail, FileKind};
    use crate::state::AppState;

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
            view.canvas = canvas;
            view.cursors = cursors;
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
            self.open_outside(space_id, path, kind);
            return;
        }
        let key = (space_id.to_owned(), path.to_owned());
        if let Some(handle) = self.file_windows.get(&key).copied() {
            if handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
            self.file_windows.remove(&key);
        }
        let app_state = cx.entity();
        let (space_id, path) = key.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.0), px(800.0)),
                cx,
            ))),
            window_min_size: Some(size(px(860.0), px(520.0))),
            app_id: Some(crate::macos_app::APP_BUNDLE_ID.to_owned()),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(file_name(&path).to_owned().into()),
                traffic_light_position: Some(TRAFFIC_LIGHTS_ORIGIN),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| FileWindow::new(app_state, space_id, path, kind, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });
        match opened {
            Ok(handle) => {
                self.file_windows.insert(key, handle.into());
            }
            Err(err) => self.spaces.action_error = Some(format!("Could not open the file: {err}")),
        }
    }

    /// A file no window edits: images, PDFs and audio open in the system's viewer; anything
    /// else (an app, a script, a folder) is only shown in Finder, never run.
    fn open_outside(&mut self, space_id: &str, path: &str, kind: FileKind) {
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
        let viewable =
            matches!(kind, FileKind::Image | FileKind::Pdf | FileKind::Audio) && full.is_file();
        let target = if viewable {
            full
        } else {
            full.parent().map_or(root, std::path::Path::to_path_buf)
        };
        let _ = open::that(target);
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
    composer: Entity<Composer>,
    canvas: CanvasState,
    /// The bots' cursors on a canvas.
    cursors: CursorBoard,
    song: song::SongState,
    text: text::TextState,
    focus: FocusHandle,
    window_handle: gpui::AnyWindowHandle,
    /// The server connection the window opened on.
    connection: u64,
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
        let composer = cx.new(|cx| {
            Composer::new(
                app_state.clone(),
                "file-composer",
                "Ask the team, @ to tag…",
                window,
                cx,
            )
            .hold_until_sent()
        });
        let composer_sub = cx.subscribe(
            &composer,
            |this, _, event: &ComposerEvent, cx| match event {
                ComposerEvent::Send(message) => this.send(message.clone().into_text(), cx),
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
        let connection = app_state.read(cx).connection_generation;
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
            composer,
            canvas: CanvasState::default(),
            cursors: CursorBoard::default(),
            song: song::SongState::default(),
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
        state.connection_generation != self.connection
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
                !view.close_confirmed && !view.orphaned(cx) && view.text.dirty(cx)
            };
            if !unsaved {
                return true;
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
                                this.save_text(window, cx);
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
            _ => None,
        }
    }

    fn send(&mut self, message: String, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx).filter(|_| !self.sending) else {
            self.finish_composer(false, cx);
            return;
        };
        self.sending = true;
        self.error = None;
        let request = FileMessageRequest {
            path: self.path.clone(),
            message,
            selection: self.selection_label(),
        };
        let id = self.space_id.clone();
        let run_id = self.run_id();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_file_message(&id, request, run_id.as_deref())
                    .await
            },
            |this, result, cx| {
                this.sending = false;
                let ok = result.is_ok();
                match result {
                    Ok(_) => this.refresh(cx),
                    Err(err) => this.error = Some(err.message),
                }
                this.finish_composer(ok, cx);
            },
        );
    }

    /// Tells the chat box whether its held message reached the server.
    /// Deferred, since a send can fail while the window is still handling the chat box's event.
    fn finish_composer(&mut self, ok: bool, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                composer.update(cx, |composer, cx| composer.finish_send(ok, window, cx));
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

    fn render_title_bar(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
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
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(space_name),
            )
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child("/"),
            )
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .truncate()
                    .child(file_name(&self.path).to_owned()),
            )
            .child(
                h_flex()
                    .h(px(20.0))
                    .px(px(7.0))
                    .items_center()
                    .rounded(RADIUS_CONTROL_SM)
                    .bg(rush.item)
                    .text_size(TYPE_EYEBROW)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .child(self.kind.label()),
            )
            .child(div().flex_1())
            .child(h_flex().pl(px(6.0)).children(avatars))
            .child(
                secondary_button("file-reveal")
                    .label("Open in Finder")
                    .icon(Icon::new(KitIcon::FolderOpen).size(px(14.0)))
                    .on_click(cx.listener(|this, _, _, cx| this.reveal(cx))),
            )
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
            empty: format!(
                "Ask the team to change this file. {} brings in the bots it needs.",
                crate::models::agent_display_name("main", &agents)
            ),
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
                            .text_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Team"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child(format!("· {}", file_name(&self.path))),
                    )
                    .child(h_flex().pl(px(6.0)).children(avatars)),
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
                                .text_size(TYPE_MICRO)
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match self.kind {
            FileKind::Canvas => self.render_canvas(rush, window, cx),
            FileKind::Song => self.render_song(rush, cx),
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
        let title = self.render_title_bar(rush, cx);
        let editor = self.render_editor(rush, window, cx);
        let team = self.render_team(rush, window, cx);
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
                    this.save_text(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(title)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().h_full().child(editor))
                    .child(team),
            )
            .child(window_drag_tracker())
    }
}

/// Element ids per window piece, so two lists in one window never collide.
fn piece_id(prefix: &str, ix: impl std::fmt::Display) -> SharedString {
    SharedString::from(format!("{prefix}-{ix}"))
}
