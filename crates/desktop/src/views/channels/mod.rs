//! Channels page (rail **Channels**): review the outside chats the bots meet on Telegram
//! without reading their transcripts (docs/features/channels.md#review). The list sits on the
//! `chrome` frame; the chosen chat shows what it is about, what the bots did and what it
//! started, beside its bots, people and notes. Rules live in [`model`].

pub mod model;

#[cfg(test)]
mod channels_tests;

/// Fixture seam for `capture_ui`: the page normally loads from the server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// `{"channels": [...] | "error": "...", "picked": "<id>", "activity": [...],
    /// "tasks": [...], "people": [...], "messages": [...], "<section>Error": "...",
    /// "detailLoading": true, "actionError": "..."}`; `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, HighlightStyle,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, StyledText, Subscription, Task, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _, h_flex,
    input::{InputEvent, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    spinner::Spinner,
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::Value;

use crate::client::ApiError;
use crate::models::AgentSummary;
use crate::shell::{WINDOW_HEADER_HEIGHT, clear_lights_beside_rail, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, PAGE_SIDEBAR_WIDTH, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM,
    RADIUS_WORK, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, destructive_button,
    dialog_entrance, dialog_surface, field_area, ghost_button, primary_button, secondary_button,
    section_label,
};
use crate::views::board::status_dot;
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::inspector_box::{INSPECTOR_ROW_PAD_X, inspector_box, inspector_section};

use self::model::{
    Channel, ChannelActivity, ChannelChange, ChannelMessage, ChannelPerson, ChannelState,
    ChannelTools, ChannelWork, ChipTone, EMPTY_BODY, EMPTY_TITLE, KindMark, NOTES_MAX_CHARS,
    NOTES_PLACEHOLDER, Tone, WorkIcon, WorkLink, activity_days, held_messages, notes_body,
    people_rows, selected_channel, state_body, state_needs_confirmation, tools_body,
    tools_need_confirmation, work_rows,
};

/// The list refreshes every 5 s and the chosen chat's review every 4 s, as the page always has.
const LIST_REFRESH: Duration = Duration::from_secs(5);
const DETAIL_REFRESH: Duration = Duration::from_secs(4);
const PAGE_PAD_X: f32 = 24.0;
/// The chosen chat's column (mock `.ch-rc`).
const CENTRE_MAX_WIDTH: f32 = 620.0;
/// The bots, people and notes panel (mock `.ins`).
const PANEL_WIDTH: f32 = 300.0;
/// Below this window width the panel moves under the chosen chat, in its scroll.
const PANEL_DOCK_MIN: f32 = 1100.0;
/// The chosen chat's header row (mock `.ch-hd`): title over platform, state on the right.
const HEADER_HEIGHT: f32 = 64.0;
const LIST_AVATAR: f32 = 36.0;
const ACTIVITY_AVATAR: f32 = 24.0;
const PANEL_AVATAR: f32 = 28.0;
const PANEL_ROW_HEIGHT: f32 = 44.0;

type Section<T> = Option<Result<T, String>>;

/// The chosen chat's review, keyed by its channel id. `None` sections are still loading.
struct Detail {
    channel_id: String,
    activity: Section<Vec<ChannelActivity>>,
    work: Section<Vec<ChannelWork>>,
    people: Section<Vec<ChannelPerson>>,
    /// A pending chat's messages; never read for other states.
    held: Section<Vec<ChannelMessage>>,
}

impl Detail {
    fn new(channel_id: String) -> Self {
        Self {
            channel_id,
            activity: None,
            work: None,
            people: None,
            held: None,
        }
    }
}

/// One review read: every section at once, each with its own answer.
struct DetailFetch {
    activity: Result<Vec<ChannelActivity>, ApiError>,
    work: Result<Vec<ChannelWork>, ApiError>,
    people: Result<Vec<ChannelPerson>, ApiError>,
    held: Option<Result<Vec<ChannelMessage>, ApiError>>,
}

/// A refresh that fails keeps what the section already shows.
fn merge<T>(slot: &mut Section<T>, next: Result<T, ApiError>) {
    match next {
        Ok(value) => *slot = Some(Ok(value)),
        Err(err) => {
            if !matches!(slot, Some(Ok(_))) {
                *slot = Some(Err(err.message));
            }
        }
    }
}

pub struct ChannelsView {
    app_state: Entity<AppState>,
    channels: Option<Result<Vec<Channel>, String>>,
    loading: bool,
    picked: Option<String>,
    detail: Option<Detail>,
    detail_loading: bool,
    notes_input: Entity<TextareaState>,
    /// Channel whose saved notes the input was last filled from.
    notes_channel: Option<String>,
    notes_draft: String,
    saving: bool,
    action_error: Option<String>,
    /// Bumped by every list read and every change, so an older answer never redraws.
    list_generation: u64,
    /// Bumped by every review read and every channel switch.
    detail_generation: u64,
    list_focus: FocusHandle,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    panel_scroll: ScrollHandle,
    last_connection_generation: u64,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChannelsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let notes_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder(NOTES_PLACEHOLDER)
        });
        let notes_sub = cx.subscribe(&notes_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.notes_draft = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let initial_gen = app_state.read(cx).connection_generation;
        // Loads as soon as the page is shown and the server is ready.
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let (next_gen, on_channels) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.active_section == NavSection::Channels,
                )
            };
            let prev_gen = this.last_connection_generation;
            if next_gen != prev_gen {
                this.last_connection_generation = next_gen;
                this.channels = None;
                this.picked = None;
                this.detail = None;
                this.loading = false;
                this.detail_loading = false;
                this.notes_channel = None;
                this.notes_draft.clear();
                this.action_error = None;
                this.list_generation = this.list_generation.wrapping_add(1);
                this.detail_generation = this.detail_generation.wrapping_add(1);
            }
            if this.channels.is_none() && this.visible(cx) {
                this.reload(cx);
            }
            if on_channels || next_gen != prev_gen {
                cx.notify();
            }
        });
        let mut view = Self {
            app_state,
            channels: None,
            loading: false,
            picked: None,
            detail: None,
            detail_loading: false,
            notes_input,
            notes_channel: None,
            notes_draft: String::new(),
            saving: false,
            action_error: None,
            list_generation: 0,
            detail_generation: 0,
            list_focus: cx.focus_handle().tab_stop(true),
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            last_connection_generation: initial_gen,
            _tasks: Vec::new(),
            _subscriptions: vec![notes_sub, state_sub],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            view.apply_fixture(fixture);
            return view;
        }
        view._tasks = vec![
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LIST_REFRESH).await;
                    let alive = this.update(cx, |view, cx| {
                        if view.visible(cx) && !view.loading {
                            view.reload(cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(DETAIL_REFRESH).await;
                    let alive = this.update(cx, |view, cx| {
                        if view.visible(cx) && !view.detail_loading {
                            view.reload_detail(cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }),
        ];
        view
    }

    #[cfg(feature = "visual-snapshot")]
    fn apply_fixture(&mut self, fixture: Value) {
        fn section<T: serde::de::DeserializeOwned>(fixture: &Value, key: &str) -> Section<T> {
            if let Some(err) = fixture.get(format!("{key}Error")).and_then(Value::as_str) {
                return Some(Err(err.to_owned()));
            }
            Some(Ok(fixture
                .get(key)
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_else(|| {
                    serde_json::from_value(Value::Array(Vec::new())).unwrap()
                })))
        }
        self.channels = Some(match fixture.get("error").and_then(Value::as_str) {
            Some(err) => Err(err.to_owned()),
            None => Ok(fixture
                .get("channels")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default()),
        });
        self.picked = fixture
            .get("picked")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let selected = self.selected().map(|c| c.id.clone());
        let loading = fixture.get("detailLoading").and_then(Value::as_bool) == Some(true);
        if let Some(id) = selected.filter(|_| !loading) {
            self.detail = Some(Detail {
                channel_id: id,
                activity: section(&fixture, "activity"),
                work: section(&fixture, "tasks"),
                people: section(&fixture, "people"),
                held: section(&fixture, "messages"),
            });
        }
        self.action_error = fixture
            .get("actionError")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }

    fn visible(&self, cx: &App) -> bool {
        let state = self.app_state.read(cx);
        state.active_section == NavSection::Channels && state.server_status.is_ready()
    }

    fn list(&self) -> &[Channel] {
        match &self.channels {
            Some(Ok(list)) => list,
            _ => &[],
        }
    }

    fn selected(&self) -> Option<&Channel> {
        selected_channel(self.list(), self.picked.as_deref())
    }

    fn run<T, F>(
        &self,
        cx: &mut Context<Self>,
        fut: F,
        on_done: impl FnOnce(&mut Self, Result<T, ApiError>, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    on_done(view, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Always sends a fresh read; an older one still in flight is ignored when it lands.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.loading = true;
        self.list_generation += 1;
        let generation = self.list_generation;
        self.run(
            cx,
            async move { api.get::<Vec<Channel>>("/api/channels").await },
            move |view, result, cx| {
                if generation != view.list_generation {
                    return;
                }
                view.loading = false;
                match result {
                    Ok(list) => {
                        let before = view.selected().map(|c| c.id.clone());
                        view.picked = model::kept_pick(&list, before.as_deref());
                        view.channels = Some(Ok(list));
                        let after = view.selected().map(|c| c.id.clone());
                        // First load, or the open channel disappeared: show the new one's
                        // review now, not on the next tick.
                        if before != after || view.detail.is_none() {
                            view.detail = None;
                            view.reload_detail(cx);
                        }
                    }
                    // A failed refresh keeps the list already shown.
                    Err(err) => {
                        if !matches!(view.channels, Some(Ok(_))) {
                            view.channels = Some(Err(err.message));
                        }
                    }
                }
            },
        );
    }

    /// Always sends a fresh review read for the channel on screen (its held messages only
    /// while it is pending); an answer for an older read or another channel is dropped.
    fn reload_detail(&mut self, cx: &mut Context<Self>) {
        let Some((id, pending)) = self
            .selected()
            .map(|c| (c.id.clone(), c.state == ChannelState::Pending))
        else {
            return;
        };
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.detail_loading = true;
        self.detail_generation += 1;
        let generation = self.detail_generation;
        let paths = (
            model::activity_path(&id),
            model::tasks_path(&id),
            model::people_path(&id),
            model::messages_path(&id),
        );
        self.run(
            cx,
            async move {
                let (activity_path, tasks_path, people_path, messages_path) = paths;
                let held = async {
                    if pending {
                        Some(api.get::<Vec<ChannelMessage>>(&messages_path).await)
                    } else {
                        None
                    }
                };
                let (activity, work, people, held) = tokio::join!(
                    api.get::<Vec<ChannelActivity>>(&activity_path),
                    api.get::<Vec<ChannelWork>>(&tasks_path),
                    api.get::<Vec<ChannelPerson>>(&people_path),
                    held,
                );
                Ok::<_, ApiError>(DetailFetch {
                    activity,
                    work,
                    people,
                    held,
                })
            },
            move |view, result, _| {
                let shown = view.selected().map(|c| c.id.clone());
                if !model::read_applies(generation, view.detail_generation, &id, shown.as_deref()) {
                    return;
                }
                view.detail_loading = false;
                let Ok(fetch) = result else {
                    return;
                };
                let detail = match &mut view.detail {
                    Some(detail) if detail.channel_id == id => detail,
                    slot => slot.insert(Detail::new(id)),
                };
                merge(&mut detail.activity, fetch.activity);
                merge(&mut detail.work, fetch.work);
                merge(&mut detail.people, fetch.people);
                match fetch.held {
                    Some(held) => merge(&mut detail.held, held),
                    None => detail.held = None,
                }
            },
        );
    }

    fn retry_detail(&mut self, cx: &mut Context<Self>) {
        self.detail = None;
        self.reload_detail(cx);
        cx.notify();
    }

    fn pick(&mut self, id: String, cx: &mut Context<Self>) {
        if self.picked.as_deref() == Some(id.as_str()) {
            return;
        }
        self.picked = Some(id);
        self.action_error = None;
        self.detail = None;
        self.detail_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.reload_detail(cx);
        cx.notify();
    }

    /// Sends one channel change. The channel the server returns replaces the shown one at
    /// once (any list read already in flight is dropped), then the list, review and
    /// attention items refresh.
    fn send(&mut self, id: &str, change: ChannelChange, body: Value, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let path = model::channel_path(id);
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some("The server is not connected.".to_owned());
            cx.notify();
            return;
        };
        self.saving = true;
        self.action_error = None;
        cx.notify();
        self.run(
            cx,
            async move {
                api.send_json::<Channel>(Method::PATCH, &path, Some(&body))
                    .await
            },
            move |view, result, cx| {
                view.saving = false;
                match result {
                    Ok(updated) => {
                        if let Some(Ok(list)) = view.channels.as_mut() {
                            model::replace_channel(list, updated);
                        }
                        // Saved notes come back trimmed: refill the field from them. A state
                        // change leaves unsaved notes being typed alone.
                        if change.refills_notes() {
                            view.notes_channel = None;
                        }
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
                view.reload(cx);
                view.reload_detail(cx);
                view.app_state.update(cx, |s, cx| s.refresh_work(cx));
            },
        );
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let ids: Vec<String> = self.list().iter().map(|c| c.id.clone()).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let current = self.selected().map(|c| c.id.clone());
        match model::step_selection(&refs, current.as_deref(), key) {
            Some(next) => {
                self.pick(ids[next].clone(), cx);
                self.list_scroll.scroll_to_item(next);
                true
            }
            None => false,
        }
    }

    fn set_state(&mut self, next: ChannelState, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.selected() else {
            return;
        };
        if channel.state == next {
            return;
        }
        let id = channel.id.clone();
        if state_needs_confirmation(channel.state, next) {
            let title = channel.display_title();
            confirm(
                cx.entity(),
                "Block this chat?",
                format!(
                    "Nobody will answer in {title} and its new messages are ignored until you change the state again."
                ),
                "Block chat",
                move |view, cx| view.send(&id, ChannelChange::State, state_body(next), cx),
                window,
                cx,
            );
        } else {
            self.send(&id, ChannelChange::State, state_body(next), cx);
        }
    }

    fn set_tools(&mut self, next: ChannelTools, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.selected() else {
            return;
        };
        if channel.tools == next {
            return;
        }
        let id = channel.id.clone();
        if tools_need_confirmation(channel.tools, next) {
            let title = channel.display_title();
            confirm(
                cx.entity(),
                "Give the bots full tools here?",
                format!(
                    "People in {title} could get the bots to run commands, read your files and change them on this computer. Turn this on only for a chat of people you trust."
                ),
                "Give full tools",
                move |view, cx| view.send(&id, ChannelChange::Tools, tools_body(next), cx),
                window,
                cx,
            );
        } else {
            self.send(&id, ChannelChange::Tools, tools_body(next), cx);
        }
    }

    fn save_notes(&mut self, cx: &mut Context<Self>) {
        // The draft belongs to the channel it was filled from.
        let Some(id) = self.notes_channel.clone() else {
            return;
        };
        match notes_body(&self.notes_draft) {
            // The saved text becomes the baseline once the list refreshes.
            Ok(body) => self.send(&id, ChannelChange::Notes, body, cx),
            Err(message) => {
                self.action_error = Some(message);
                cx.notify();
            }
        }
    }

    fn open_work(&self, link: &WorkLink, cx: &mut Context<Self>) {
        // A task opens its Board drawer; what needs the operator goes where the Attention
        // List sends it (the Board).
        let task_id = match link {
            WorkLink::Task(id) => Some(id.clone()),
            WorkLink::Attention => None,
        };
        self.app_state
            .update(cx, |s, cx| s.open_board_task(task_id, cx));
    }
}

/// A confirmation whose only saving button is the red one; Cancel, Escape and Enter keep things.
fn confirm(
    view: Entity<ChannelsView>,
    title: &'static str,
    body: String,
    ok_label: &'static str,
    on_ok: impl Fn(&mut ChannelsView, &mut Context<ChannelsView>) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let body: SharedString = body.into();
    window.open_dialog(cx, move |d, _, cx| {
        let view = view.clone();
        let on_ok = on_ok.clone();
        d.title(title)
            .w(px(440.0))
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .line_height(px(20.0))
                    .child(body.clone()),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button("channels-confirm-cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        destructive_button("channels-confirm-ok")
                            .label(ok_label)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                let on_ok = on_ok.clone();
                                view.update(cx, |this, cx| on_ok(this, cx));
                            }),
                    ),
            )
            .entrance(dialog_entrance())
            .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

fn tone_color(tone: Tone, rush: &RushTheme) -> Hsla {
    match tone {
        Tone::Positive => rush.success_fill,
        Tone::Attention => rush.attention_fill,
        Tone::Danger => rush.danger,
        Tone::Neutral => rush.icon,
    }
}

fn line(value: impl Into<SharedString>, size: gpui::Pixels, color: Hsla) -> gpui::Div {
    div()
        .text_size(size)
        .line_height(px(if size == TYPE_MICRO { 16.0 } else { 18.0 }))
        .text_color(color)
        .child(value.into())
}

fn dot(color: Hsla) -> gpui::Div {
    div().flex_shrink_0().size(px(6.0)).rounded_full().bg(color)
}

/// "● Active": the state's dot and label.
fn state_mark(state: ChannelState, rush: &RushTheme) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .items_center()
        .child(dot(tone_color(state.tone(), rush)))
        .child(line(state.label(), TYPE_MICRO, rush.text_muted))
        .into_any_element()
}

fn error_line(message: &str, rush: &RushTheme) -> AnyElement {
    h_flex()
        .gap_1p5()
        .items_start()
        .child(
            Icon::new(IconName::CircleX)
                .size(px(14.0))
                .mt(px(1.0))
                .text_color(rush.danger),
        )
        .child(div().flex_1().min_w_0().child(line(
            message.to_owned(),
            TYPE_MICRO,
            rush.text_muted,
        )))
        .into_any_element()
}

fn loading_line(label: &'static str, rush: &RushTheme) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .child(Spinner::new().small().color(rush.text_muted))
        .child(line(label, TYPE_SECONDARY, rush.text_muted))
        .into_any_element()
}

/// A section of the chosen chat (mock `.ch-sec`): its label, an optional note on the right,
/// then its body.
fn centre_section(
    label: &'static str,
    note: Option<String>,
    body: impl IntoElement,
    rush: &RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .px(px(2.0))
                .gap_2()
                .items_center()
                .child(section_label(label, rush))
                .when_some(note, |this, note| {
                    this.child(div().flex_1())
                        .child(line(note, TYPE_MICRO, rush.text_subtle))
                }),
        )
        .child(body)
        .into_any_element()
}

/// A section that could not load, quietly, with a way to ask again; the rest of the page
/// keeps working.
fn section_error(
    id: &'static str,
    message: &'static str,
    rush: &RushTheme,
    cx: &mut Context<ChannelsView>,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .child(div().flex_1().min_w_0().child(error_line(message, rush)))
        .child(
            ghost_button(id)
                .label("Try again")
                .on_click(cx.listener(|this, _, _, cx| this.retry_detail(cx))),
        )
        .into_any_element()
}

/// A 28px initial avatar for a person (mock `.ch-seat.person`).
fn person_avatar(initial: String, rush: &RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(PANEL_AVATAR))
        .rounded_full()
        .bg(rush.item)
        .flex()
        .items_center()
        .justify_center()
        .text_size(TYPE_MICRO)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_muted)
        .child(initial)
        .into_any_element()
}

/// A panel box row (mock `.ch-seat`): avatar, name over an optional subline, role on the right.
/// Rows are read-only, so they have no hover fill.
fn panel_row(
    leading: AnyElement,
    name: String,
    sub: Option<String>,
    role: String,
    rush: &RushTheme,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(PANEL_ROW_HEIGHT))
        .px(px(INSPECTOR_ROW_PAD_X))
        .py_1p5()
        .gap_2p5()
        .items_center()
        .child(leading)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(name),
                )
                .when_some(sub, |this, sub| {
                    this.child(
                        div()
                            .truncate()
                            .child(line(sub, TYPE_MICRO, rush.text_subtle)),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_subtle)
                .child(role),
        )
        .into_any_element()
}

/// A quiet line inside a panel box.
fn panel_note(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .px(px(INSPECTOR_ROW_PAD_X))
        .py_3()
        .child(line(text, TYPE_MICRO, rush.text_muted))
        .into_any_element()
}

/// The bold bot names in an activity sentence, as one wrapping line.
fn activity_text(item: &ChannelActivity) -> StyledText {
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        ..Default::default()
    };
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in item.sentence() {
        let start = text.len();
        text.push_str(&span.text);
        if span.strong {
            highlights.push((start..text.len(), strong));
        }
    }
    // The task title came from a bot's untrusted turn: plain text after the sentence.
    if let Some(title) = item.detail() {
        text.push_str(": ");
        text.push_str(title);
    }
    StyledText::new(text).with_highlights(highlights)
}

impl ChannelsView {
    fn render_sidebar(
        &self,
        selected: Option<&str>,
        focused: bool,
        rush: &RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = match &self.channels {
            Some(Ok(list)) => Some(list.len()),
            _ => None,
        };
        let rows = self.list().iter().map(|channel| {
            let is_selected = selected == Some(channel.id.as_str());
            let id = channel.id.clone();
            let meta = channel.list_meta();
            let avatar = div()
                .flex_shrink_0()
                .size(px(LIST_AVATAR))
                .rounded_full()
                .bg(rush.canvas)
                .border_1()
                .border_color(rush.hair)
                .flex()
                .items_center()
                .justify_center()
                .text_color(rush.icon)
                .map(|this| match channel.kind_mark() {
                    KindMark::Group => this.child(Icon::new(KitIcon::Users).size(px(16.0))),
                    KindMark::Topic => this.child(Icon::new(KitIcon::Hash).size(px(16.0))),
                    KindMark::Initial(letter) => this
                        .text_size(TYPE_BODY)
                        .font_weight(FontWeight::MEDIUM)
                        .child(letter),
                });
            h_flex()
                .id(SharedString::from(format!("channel-row-{}", channel.id)))
                .w_full()
                .p_2()
                .gap_2p5()
                .items_center()
                .rounded(RADIUS_MD)
                .border_1()
                // Keyboard focus shows on the selected row only, not around the whole list.
                .border_color(if is_selected && focused {
                    rush.accent
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .map(|this| {
                    if is_selected {
                        this.bg(rush.selection)
                    } else {
                        this.hover(|s| s.bg(rush.fill))
                    }
                })
                .active(|s| s.bg(rush.selection))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.list_focus, cx);
                    this.pick(id.clone(), cx)
                }))
                .child(avatar)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_px()
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(TYPE_BODY)
                                        .line_height(px(20.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rush.text)
                                        .child(channel.display_title()),
                                )
                                .child(state_mark(channel.state, rush)),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .text_color(if meta.waiting {
                                    rush.attention
                                } else {
                                    rush.text_muted
                                })
                                .child(meta.text),
                        ),
                )
        });

        let header = window_drag(h_flex().id("channels-sidebar-header"))
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(clear_lights_beside_rail(px(16.0), window))
            .pr_4()
            .gap_2()
            .items_center()
            .child(
                div()
                    .text_size(TYPE_BODY)
                    .line_height(px(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child("Channels"),
            )
            .when_some(count, |this, n| {
                this.child(line(n.to_string(), TYPE_MICRO, rush.text_subtle))
            });

        // One tab stop for the whole list; ↑/↓/Home/End open the previous/next channel.
        v_flex()
            .w(px(PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(header)
            .child(
                div()
                    .id("channels-list")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.list_focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if this.step(event.keystroke.key.as_str(), cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .child(v_flex().w_full().px_2().pb_3().gap_0p5().children(rows))
                    .vertical_scrollbar(&self.list_scroll),
            )
            .into_any_element()
    }

    fn render_header(
        &self,
        channel: &Channel,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let state_menu = secondary_button("channel-state")
            .disabled(self.saving)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(dot(tone_color(channel.state.tone(), rush)))
                    .child(channel.state.label())
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(12.0))
                            .text_color(rush.icon),
                    ),
            )
            .dropdown_menu({
                let current = channel.state;
                move |menu, _, _| {
                    ChannelState::ALL
                        .iter()
                        .fold(menu.min_w(px(150.0)), |menu, state| {
                            let entity = entity.clone();
                            let state = *state;
                            menu.item(
                                PopupMenuItem::new(state.label())
                                    .checked(state == current)
                                    .on_click(move |_, window, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.set_state(state, window, cx)
                                        });
                                    }),
                            )
                        })
                }
            });
        window_drag(h_flex().id("channel-header"))
            .w_full()
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .pl(px(PAGE_PAD_X))
            .pr_5()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(channel.display_title()),
                    )
                    .child(line(
                        model::platform_label(&channel.platform).to_owned(),
                        TYPE_MICRO,
                        rush.text_subtle,
                    )),
            )
            .child(state_menu)
            .into_any_element()
    }

    fn render_summary(&self, channel: &Channel, rush: &RushTheme) -> Option<AnyElement> {
        let summary = channel.summary.trim();
        (!summary.is_empty()).then(|| {
            centre_section(
                "What it’s about",
                None,
                div()
                    .w_full()
                    .p_4()
                    .rounded(RADIUS_LG)
                    .bg(rush.item)
                    .text_size(TYPE_BODY)
                    .line_height(px(22.0))
                    .text_color(rush.text)
                    // Written by the lead from outside text: plain, never markup.
                    .child(summary.to_owned()),
                rush,
            )
        })
    }

    /// What the bots did. `show_empty` keeps the section (with a quiet line) when nothing
    /// happened yet; a pending chat hides it instead.
    fn render_activity(
        &self,
        detail: &Detail,
        show_empty: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const LABEL: &str = "What the bots did";
        let items = match &detail.activity {
            None => return None,
            Some(Err(_)) => {
                return Some(centre_section(
                    LABEL,
                    None,
                    section_error(
                        "channel-activity-retry",
                        "Couldn't load what the bots did.",
                        rush,
                        cx,
                    ),
                    rush,
                ));
            }
            Some(Ok(items)) => items,
        };
        if items.is_empty() {
            return show_empty.then(|| {
                centre_section(
                    LABEL,
                    None,
                    div()
                        .px(px(2.0))
                        .child(line("Nothing yet.", TYPE_SECONDARY, rush.text_muted)),
                    rush,
                )
            });
        }
        let agents = self.app_state.read(cx).agents.clone();
        let days = activity_days(items, &chrono::Local::now());
        let first_label = days.first().map(|d| d.label.clone());
        let mut body = v_flex().w_full();
        for (index, day) in days.iter().enumerate() {
            if index > 0 {
                body = body.child(
                    h_flex()
                        .w_full()
                        .pt_3()
                        .pb_1()
                        .px(px(2.0))
                        .justify_end()
                        .child(line(day.label.clone(), TYPE_MICRO, rush.text_subtle)),
                );
            }
            for (item, time) in &day.rows {
                body = body.child(activity_row(item, time, &agents, rush, cx));
            }
        }
        Some(centre_section(LABEL, first_label, body, rush))
    }

    fn render_work(
        &self,
        detail: &Detail,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const LABEL: &str = "Started from this chat";
        let items = match &detail.work {
            None => return None,
            Some(Err(_)) => {
                return Some(centre_section(
                    LABEL,
                    None,
                    section_error("channel-work-retry", "Couldn't load the tasks.", rush, cx),
                    rush,
                ));
            }
            Some(Ok(items)) if items.is_empty() => return None,
            Some(Ok(items)) => items,
        };
        let rows = work_rows(items)
            .into_iter()
            .enumerate()
            .map(|(index, item)| work_row(index, item, rush, cx));
        Some(centre_section(
            LABEL,
            None,
            v_flex().w_full().gap_1p5().children(rows),
            rush,
        ))
    }

    fn render_held(&self, detail: &Detail, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        const LABEL: &str = "Waiting messages";
        let messages = match &detail.held {
            None => {
                return centre_section(LABEL, None, loading_line("Loading messages…", rush), rush);
            }
            Some(Err(_)) => {
                return centre_section(
                    LABEL,
                    None,
                    section_error(
                        "channel-held-retry",
                        "Couldn't load the messages.",
                        rush,
                        cx,
                    ),
                    rush,
                );
            }
            Some(Ok(messages)) => messages,
        };
        let held = held_messages(messages);
        if held.is_empty() {
            return centre_section(
                LABEL,
                None,
                div().px(px(2.0)).child(line(
                    "No messages are waiting.",
                    TYPE_SECONDARY,
                    rush.text_muted,
                )),
                rush,
            );
        }
        let now = chrono::Local::now();
        let rows = held.into_iter().map(|message| {
            v_flex()
                .w_full()
                .gap_1()
                .px_3()
                .py_2p5()
                .rounded(RADIUS_MD)
                .bg(rush.item)
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(TYPE_SECONDARY)
                                .line_height(px(18.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(message.sender().to_owned()),
                        )
                        .child(line(
                            crate::models::brain::format_when(&message.created_at, &now),
                            TYPE_MICRO,
                            rush.text_subtle,
                        )),
                )
                // Plain text, never markup: the text came from an outside chat.
                .child(
                    div()
                        .w_full()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(20.0))
                        .text_color(rush.text)
                        .child(message.text.clone()),
                )
        });
        centre_section(
            LABEL,
            None,
            v_flex().w_full().gap_1p5().children(rows),
            rush,
        )
    }

    /// The chosen chat's sections in reading order. A pending chat leads with the messages
    /// that wait on the operator; the others with what the chat is about.
    fn render_centre(
        &self,
        channel: &Channel,
        stacked: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut sections: Vec<AnyElement> = Vec::new();
        if let Some(err) = self.action_error.clone() {
            sections.push(error_line(&err, rush));
        }
        let detail = self.detail.as_ref().filter(|d| d.channel_id == channel.id);
        match detail {
            None => sections.push(loading_line("Loading…", rush)),
            Some(detail) if channel.state == ChannelState::Pending => {
                sections.push(self.render_held(detail, rush, cx));
                sections.extend(self.render_activity(detail, false, rush, cx));
                sections.extend(self.render_work(detail, rush, cx));
            }
            Some(detail) => {
                sections.extend(self.render_summary(channel, rush));
                sections.extend(self.render_activity(detail, true, rush, cx));
                sections.extend(self.render_work(detail, rush, cx));
            }
        }
        if stacked {
            sections.extend(self.render_panel_sections(channel, rush, cx));
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_header(channel, rush, cx))
            .child(
                div()
                    .id("channel-detail")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_scroll)
                    .child(
                        div().w_full().px(px(PAGE_PAD_X)).pt_1().pb_6().child(
                            v_flex()
                                .w_full()
                                .max_w(px(CENTRE_MAX_WIDTH))
                                .mx_auto()
                                .gap_6()
                                .children(sections),
                        ),
                    )
                    .vertical_scrollbar(&self.detail_scroll),
            )
            .into_any_element()
    }

    /// Bots, people and notes: the panel's sections, also stacked under the chat when narrow.
    fn render_panel_sections(
        &self,
        channel: &Channel,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let agents = self.app_state.read(cx).agents.clone();
        let bot_rows: Vec<AnyElement> = if channel.seats.is_empty() {
            vec![panel_note("No bot is seated in this chat.", rush)]
        } else {
            channel
                .seats
                .iter()
                .map(|seat| {
                    panel_row(
                        bot_avatar(&seat.bot_id, &agents, cx),
                        seat.bot_name.clone(),
                        seat.account_username
                            .as_deref()
                            .filter(|u| !u.is_empty())
                            .map(|u| format!("@{u}")),
                        seat.role.label().to_owned(),
                        rush,
                    )
                })
                .collect()
        };

        let people = self
            .detail
            .as_ref()
            .filter(|d| d.channel_id == channel.id)
            .and_then(|d| d.people.as_ref());
        let people_rows: Vec<AnyElement> = match people {
            None => vec![panel_note("Loading…", rush)],
            Some(Err(_)) => vec![
                div()
                    .pl(px(INSPECTOR_ROW_PAD_X))
                    .pr_1()
                    .py_1()
                    .child(section_error(
                        "channel-people-retry",
                        "Couldn't load people.",
                        rush,
                        cx,
                    ))
                    .into_any_element(),
            ],
            Some(Ok(list)) if list.is_empty() => {
                vec![panel_note("Nobody has written here yet.", rush)]
            }
            Some(Ok(list)) => people_rows(list)
                .into_iter()
                .map(|row| {
                    panel_row(
                        person_avatar(row.initial, rush),
                        row.name,
                        None,
                        row.role,
                        rush,
                    )
                })
                .collect(),
        };

        let notes_count = self.notes_draft.chars().count();
        let notes_changed = model::notes_dirty(&self.notes_draft, &channel.notes);
        let over = notes_count > NOTES_MAX_CHARS;
        let notes = v_flex()
            .w_full()
            .gap_2()
            .child(field_area(&self.notes_input))
            .child(
                h_flex()
                    .w_full()
                    .px(px(2.0))
                    .gap_3()
                    .items_center()
                    .child(line(
                        format!("{notes_count} / {NOTES_MAX_CHARS}"),
                        TYPE_MICRO,
                        if over { rush.danger } else { rush.text_subtle },
                    ))
                    .child(div().flex_1())
                    .child(
                        secondary_button("channel-save-notes")
                            .label("Save notes")
                            .disabled(!notes_changed || self.saving || over)
                            .on_click(cx.listener(|this, _, _, cx| this.save_notes(cx))),
                    ),
            );

        let full = channel.tools == ChannelTools::Full;
        let tools_row = h_flex()
            .w_full()
            .px(px(INSPECTOR_ROW_PAD_X))
            .py_2p5()
            .gap_3()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(line("Full tools", TYPE_SECONDARY, rush.text))
                    .child(line(
                        channel.tools.description(),
                        TYPE_MICRO,
                        rush.text_muted,
                    )),
            )
            .child(
                Switch::new("channel-full-tools")
                    .checked(full)
                    .small()
                    .color(rush.accent)
                    .disabled(self.saving)
                    .on_change(cx.listener(|this, checked: &bool, window, cx| {
                        let next = if *checked {
                            ChannelTools::Full
                        } else {
                            ChannelTools::Restricted
                        };
                        this.set_tools(next, window, cx);
                    })),
            )
            .into_any_element();

        vec![
            inspector_section("Bots in this chat", inspector_box(bot_rows, *rush), *rush),
            inspector_section("People", inspector_box(people_rows, *rush), *rush),
            inspector_section(
                "What the bots can use",
                inspector_box([tools_row], *rush),
                *rush,
            ),
            inspector_section("Notes for the bots", notes, *rush),
        ]
    }

    fn render_panel(
        &self,
        channel: &Channel,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sections = self.render_panel_sections(channel, rush, cx);
        div()
            .id("channel-panel")
            .relative()
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(rush.hair)
            .overflow_y_scroll()
            .track_scroll(&self.panel_scroll)
            .child(
                v_flex()
                    .w_full()
                    .px_4()
                    .pt_5()
                    .pb_6()
                    .gap_5()
                    .children(sections),
            )
            .vertical_scrollbar(&self.panel_scroll)
            .into_any_element()
    }

    /// The work area when there is no chat to show: loading, an error, or no chats yet.
    fn render_status(&self, rush: &RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ready = self.app_state.read(cx).server_status.is_ready();
        let body = match &self.channels {
            None => loading_line(
                if ready {
                    "Loading channels…"
                } else {
                    "Waiting for the server…"
                },
                rush,
            ),
            Some(Err(err)) => v_flex()
                .gap_2()
                .child(error_line(
                    &format!("Channels are unavailable: {err}"),
                    rush,
                ))
                .child(
                    h_flex().child(
                        primary_button("channels-retry")
                            .label("Try again")
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.channels = None;
                                this.reload(cx);
                            })),
                    ),
                )
                .into_any_element(),
            Some(Ok(list)) if list.is_empty() => v_flex()
                .gap_1()
                .max_w(px(560.0))
                .child(
                    div()
                        .text_size(TYPE_BODY)
                        .line_height(px(20.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(EMPTY_TITLE),
                )
                .child(line(EMPTY_BODY, TYPE_SECONDARY, rush.text_muted))
                .into_any_element(),
            Some(Ok(_)) => return None,
        };
        Some(
            v_flex()
                .size_full()
                .child(
                    window_drag(h_flex().id("channels-empty-header"))
                        .w_full()
                        .h(WINDOW_HEADER_HEIGHT)
                        .flex_shrink_0(),
                )
                .child(div().px(px(PAGE_PAD_X)).child(body))
                .into_any_element(),
        )
    }
}

fn bot_avatar(bot_id: &str, agents: &[AgentSummary], cx: &App) -> AnyElement {
    render_bot_avatar(
        agents.iter().find(|a| a.id == bot_id),
        bot_id,
        PANEL_AVATAR,
        cx,
    )
}

/// A row of what the bots did (mock `.ch-act`): the bot's face, the sentence with any
/// failure under it, the time.
fn activity_row(
    item: &ChannelActivity,
    time: &str,
    agents: &[AgentSummary],
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    let face = if item.bot_id.is_empty() {
        person_avatar(model::initial(&item.bot_name), rush)
    } else {
        render_bot_avatar(
            agents.iter().find(|a| a.id == item.bot_id),
            &item.bot_id,
            ACTIVITY_AVATAR,
            cx,
        )
    };
    h_flex()
        .w_full()
        .px_2p5()
        .py_2()
        .gap_2p5()
        .items_start()
        .child(div().flex_shrink_0().size(px(ACTIVITY_AVATAR)).child(face))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                // 20px lines, the first centred on the 24px face.
                .pt_0p5()
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(20.0))
                        .text_color(rush.text)
                        .child(activity_text(item)),
                )
                .when_some(item.failure().map(str::to_owned), |this, label| {
                    this.child(error_line(&label, rush))
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(TYPE_MICRO)
                .line_height(px(24.0))
                .text_color(rush.text_subtle)
                .child(time.to_owned()),
        )
        .into_any_element()
}

/// A row of what the chat started (mock `.ch-out`): kind icon, title over the bot, status
/// chip, and a chevron when it opens somewhere.
fn work_row(
    index: usize,
    item: &ChannelWork,
    rush: &RushTheme,
    cx: &mut Context<ChannelsView>,
) -> AnyElement {
    let icon = match item.icon() {
        WorkIcon::Task => KitIcon::Columns3,
        WorkIcon::Question => KitIcon::CircleQuestionMark,
        WorkIcon::Blocker => KitIcon::CircleAlert,
        WorkIcon::Review => KitIcon::Eye,
    };
    let (label, tone) = item.chip();
    let chip = h_flex()
        .flex_shrink_0()
        .h(px(22.0))
        .px_2()
        .gap_1p5()
        .items_center()
        .rounded(RADIUS_PILL)
        .bg(rush.canvas)
        .text_size(TYPE_MICRO)
        .font_weight(FontWeight::MEDIUM)
        .map(|this| match tone {
            ChipTone::NeedsYou => this
                .text_color(rush.attention)
                .child(dot(rush.attention_fill)),
            ChipTone::Board(tone) => this
                .text_color(rush.text_muted)
                .child(status_dot(tone, *rush)),
        })
        .child(label);
    let link = item.link();
    h_flex()
        .id(("channel-work", index))
        .w_full()
        .py_2p5()
        .pl_3()
        .pr_2p5()
        .gap_3()
        .items_center()
        .rounded(RADIUS_MD)
        .bg(rush.item)
        .child(
            div()
                .flex_shrink_0()
                .size(px(32.0))
                .rounded(RADIUS_SM)
                .bg(rush.canvas)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(16.0)).text_color(rush.icon)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(item.title.clone()),
                )
                .child(line(item.byline().to_owned(), TYPE_MICRO, rush.text_subtle)),
        )
        .child(chip)
        .when_some(link, |this, link| {
            this.cursor_pointer()
                .hover(|s| s.bg(rush.fill))
                .active(|s| s.bg(rush.selection))
                .on_click(cx.listener(move |this, _, _, cx| this.open_work(&link, cx)))
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(16.0))
                        .text_color(rush.icon),
                )
        })
        .into_any_element()
}

impl Render for ChannelsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let selected = self.selected().cloned();
        // Fill the notes from the server whenever another channel opens (or after a save).
        if let Some(channel) = &selected
            && self.notes_channel.as_deref() != Some(channel.id.as_str())
        {
            self.notes_channel = Some(channel.id.clone());
            self.notes_draft = channel.notes.clone();
            let notes = channel.notes.clone();
            self.notes_input
                .update(cx, |input, cx| input.set_value(notes, window, cx));
        }

        let sidebar = self.render_sidebar(
            selected.as_ref().map(|c| c.id.as_str()),
            self.list_focus.is_focused(window),
            &rush,
            window,
            cx,
        );
        let stacked = f32::from(window.viewport_size().width) < PANEL_DOCK_MIN;
        let content = match (self.render_status(&rush, cx), selected) {
            (Some(status), _) => status,
            (None, Some(channel)) => h_flex()
                .size_full()
                .child(self.render_centre(&channel, stacked, &rush, cx))
                .when(!stacked, |this| {
                    this.child(self.render_panel(&channel, &rush, cx))
                })
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };

        h_flex().id("channels").size_full().child(sidebar).child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rush.canvas)
                .rounded_tl(RADIUS_WORK)
                .rounded_bl(RADIUS_WORK)
                .child(content),
        )
    }
}
