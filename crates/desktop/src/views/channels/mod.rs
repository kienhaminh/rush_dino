//! Channels page (sidebar **Channels**): review the outside chats the bots meet on Telegram
//! without reading their transcripts (docs/features/channels.md#review). The list sits on the
//! `chrome` frame, pending chats stacked above the rest; the chosen chat shows its context,
//! what it started, the latest lesson the bots learned there and the operator's rules for the
//! bots, beside who is in it. Page rules live in [`model`].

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

    /// `{"channels": [...] | "error": "...", "picked": "<id>", "lessons": [...],
    /// "tasks": [...], "people": [...], "messages": [...], "<section>Error": "...",
    /// "detailLoading": true, "actionError": "..."}` or `{"loading": true}` (no answer yet);
    /// `None` clears it.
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
    Disableable, Icon, IconName, h_flex,
    input::{InputEvent, TextareaState},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::Value;

use crate::client::ApiError;
use crate::models::AgentSummary;
use crate::shell::{WINDOW_HEADER_HEIGHT, row_start, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::error_line;
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{
    self, ActiveRushTheme as _, RushTheme, SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY,
    detail_heading, field_area, secondary_button,
};
use crate::views::board::board_dot;
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::inspector_box::{INSPECTOR_ROW_PAD_X, inspector_section};

use self::model::{
    Channel, ChannelChange, ChannelMemory, ChannelMessage, ChannelPerson, ChannelState,
    ChannelWork, ChipTone, EMPTY_BODY, EMPTY_TITLE, KindMark, MemoryItem, MemoryKind,
    NOTES_MAX_CHARS, NOTES_PLACEHOLDER, Tone, WorkIcon, WorkLink, held_groups, held_messages,
    list_sections, notes_body, notes_count_shown, people_rows, selected_channel, state_body,
    state_needs_confirmation, work_rows,
};
use crate::theme::TypeScale as _;

/// The list refreshes every 5 s and the chosen chat's review every 4 s, as the page always has.
const LIST_REFRESH: Duration = Duration::from_secs(5);
const DETAIL_REFRESH: Duration = Duration::from_secs(4);
/// The chosen chat's column (mock `.ch-rc`).
const CENTRE_MAX_WIDTH: f32 = 620.0;
/// The panel of who is in the chat (mock `.ins`).
const PANEL_WIDTH: f32 = 300.0;
/// Below this width beside the list (the window less the app sidebar and the list column), the
/// panel moves under the chosen chat, in its scroll: the chat keeps about 460px beside it.
const PANEL_DOCK_MIN: f32 = 760.0;
const LIST_AVATAR: f32 = 32.0;
/// Rows the list shows as skeletons before the first answer.
const LIST_SKELETON_ROWS: usize = 4;
/// Width of the list column at the left of the work panel.
const LIST_WIDTH: f32 = 280.0;
/// The face or icon at the start of a row in the chosen chat's stacks.
const ROW_MARK: f32 = 20.0;
const PANEL_AVATAR: f32 = 24.0;
/// One-line rows in the panel's "In This Chat" box.
const PANEL_ROW_HEIGHT: f32 = 36.0;
/// Side inset of rows in the chosen chat's stacks, so faces, icons and text line up.
const STACK_PAD_X: f32 = 8.0;

type Section<T> = Option<Result<T, String>>;

/// The chosen chat's review, keyed by its channel id. `None` sections are still loading.
struct Detail {
    channel_id: String,
    memory: Section<ChannelMemory>,
    work: Section<Vec<ChannelWork>>,
    people: Section<Vec<ChannelPerson>>,
    /// A pending chat's messages; never read for other states.
    held: Section<Vec<ChannelMessage>>,
}

impl Detail {
    fn new(channel_id: String) -> Self {
        Self {
            channel_id,
            memory: None,
            work: None,
            people: None,
            held: None,
        }
    }
}

/// One review read: every section at once, each with its own answer.
struct DetailFetch {
    memory: Result<ChannelMemory, ApiError>,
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
    last_server_identity: Option<crate::state::ServerIdentity>,
    was_visible: bool,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChannelsView {
    fn hydrate_list_from_cache(&mut self, identity: Option<&crate::state::ServerIdentity>) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            return;
        }
        let Some(social) = identity.map(crate::client::app_cache::load_social) else {
            return;
        };
        let Some(raw) = social.channels_list else {
            return;
        };
        let Ok(list) = serde_json::from_value::<Vec<Channel>>(raw) else {
            return;
        };
        self.picked = model::kept_pick(&list, social.picked_channel.as_deref());
        self.channels = Some(Ok(list));
        if let Some(id) = self.selected().map(|c| c.id.clone()) {
            self.hydrate_detail_from_cache(identity, &id);
        }
    }

    fn hydrate_detail_from_cache(
        &mut self,
        identity: Option<&crate::state::ServerIdentity>,
        channel_id: &str,
    ) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            return;
        }
        let Some(cached) = identity.and_then(|id| {
            crate::client::app_cache::load_social(id)
                .channel_details
                .remove(channel_id)
        }) else {
            return;
        };
        let mut detail = Detail::new(channel_id.to_owned());
        detail.memory = cached
            .memory
            .and_then(|v| serde_json::from_value::<ChannelMemory>(v).ok())
            .map(Ok);
        detail.work = cached
            .work
            .and_then(|v| serde_json::from_value::<Vec<ChannelWork>>(v).ok())
            .map(Ok);
        detail.people = cached
            .people
            .and_then(|v| serde_json::from_value::<Vec<ChannelPerson>>(v).ok())
            .map(Ok);
        detail.held = cached
            .held
            .and_then(|v| serde_json::from_value::<Vec<ChannelMessage>>(v).ok())
            .map(Ok);
        if detail.memory.is_some()
            || detail.work.is_some()
            || detail.people.is_some()
            || detail.held.is_some()
        {
            self.detail = Some(detail);
        }
    }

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
        let (initial_gen, initial_identity, initial_visible) = {
            let s = app_state.read(cx);
            (
                s.connection_generation,
                s.server_identity(),
                s.active_section == NavSection::Channels && s.server_status.is_ready(),
            )
        };
        // Loads as soon as the page is shown and the server is ready.
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let (next_gen, next_identity, on_channels) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.server_identity(),
                    s.active_section == NavSection::Channels,
                )
            };
            let change = crate::state::classify_connection_change(
                this.last_connection_generation,
                next_gen,
                this.last_server_identity.as_ref(),
                next_identity.as_ref(),
            );
            match change {
                crate::state::ConnectionChange::SwitchedServer => {
                    this.last_connection_generation = next_gen;
                    this.last_server_identity = next_identity.clone();
                    this.channels = None;
                    this.picked = None;
                    this.detail = None;
                    this.loading = false;
                    this.detail_loading = false;
                    this.saving = false;
                    this.notes_channel = None;
                    this.notes_draft.clear();
                    this.action_error = None;
                    this.list_generation = this.list_generation.wrapping_add(1);
                    this.detail_generation = this.detail_generation.wrapping_add(1);
                    this.hydrate_list_from_cache(next_identity.as_ref());
                }
                crate::state::ConnectionChange::ReconnectedSameServer => {
                    this.last_connection_generation = next_gen;
                    this.loading = false;
                    this.detail_loading = false;
                    this.list_generation = this.list_generation.wrapping_add(1);
                    this.detail_generation = this.detail_generation.wrapping_add(1);
                    if this.visible(cx) {
                        this.reload(cx);
                        this.reload_detail(cx);
                    }
                }
                crate::state::ConnectionChange::None => {}
            }
            let visible = this.visible(cx);
            let entered = visible && !this.was_visible;
            this.was_visible = visible;
            if visible && (this.channels.is_none() || entered) && !this.loading {
                this.reload(cx);
            }
            if on_channels || change != crate::state::ConnectionChange::None {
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
            last_server_identity: initial_identity.clone(),
            was_visible: initial_visible,
            _tasks: Vec::new(),
            _subscriptions: vec![notes_sub, state_sub],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            view.apply_fixture(fixture);
            return view;
        }
        view.hydrate_list_from_cache(initial_identity.as_ref());
        if initial_visible {
            view.reload(cx);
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
        if fixture.get("loading").and_then(Value::as_bool) == Some(true) {
            return;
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
                memory: section(&fixture, "memory"),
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
        let req_identity = self.app_state.read(cx).server_identity();
        self.loading = true;
        self.list_generation += 1;
        let generation = self.list_generation;
        self.run(
            cx,
            async move { api.get_json("/api/channels").await },
            move |view, result, cx| {
                if generation != view.list_generation {
                    return;
                }
                view.loading = false;
                match result {
                    Ok(raw) => match serde_json::from_value::<Vec<Channel>>(raw.clone()) {
                        Ok(list) => {
                            let before = view.selected().map(|c| c.id.clone());
                            view.picked = model::kept_pick(&list, before.as_deref());
                            if let Some(identity) = req_identity
                                && view.last_server_identity.as_ref() == Some(&identity)
                            {
                                let rt = view.app_state.read(cx).runtime().clone();
                                let picked = view.picked.clone();
                                crate::client::app_cache::update_social(
                                    &identity,
                                    rt.handle(),
                                    |cache| {
                                        cache.channels_list = Some(raw);
                                        cache.picked_channel = picked;
                                    },
                                );
                            }
                            view.channels = Some(Ok(list));
                            let after = view.selected().map(|c| c.id.clone());
                            // First load, or the open channel disappeared: show the new one's
                            // review now, not on the next tick.
                            if before != after {
                                view.action_error = None;
                            }
                            if before != after || view.detail.is_none() {
                                view.detail = None;
                                if let Some(ref id) = after {
                                    let identity = view.last_server_identity.clone();
                                    view.hydrate_detail_from_cache(identity.as_ref(), id);
                                }
                                view.reload_detail(cx);
                            }
                        }
                        Err(err) => {
                            if !matches!(view.channels, Some(Ok(_))) {
                                view.channels = Some(Err(err.to_string()));
                            }
                        }
                    },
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
        let req_identity = self.app_state.read(cx).server_identity();
        self.detail_loading = true;
        self.detail_generation += 1;
        let generation = self.detail_generation;
        let paths = (
            model::memory_path(&id),
            model::tasks_path(&id),
            model::people_path(&id),
            model::messages_path(&id),
        );
        self.run(
            cx,
            async move {
                let (memory_path, tasks_path, people_path, messages_path) = paths;
                let held = async {
                    if pending {
                        Some(api.get_json(&messages_path).await)
                    } else {
                        None
                    }
                };
                let (memory, work, people, held) = tokio::join!(
                    api.get_json(&memory_path),
                    api.get_json(&tasks_path),
                    api.get_json(&people_path),
                    held,
                );
                Ok::<_, ApiError>((memory, work, people, held))
            },
            move |view, result, cx| {
                let shown = view.selected().map(|c| c.id.clone());
                if !model::read_applies(generation, view.detail_generation, &id, shown.as_deref()) {
                    return;
                }
                view.detail_loading = false;
                let Ok((memory_raw, work_raw, people_raw, held_raw)) = result else {
                    return;
                };
                fn decode<T: serde::de::DeserializeOwned>(
                    res: Result<Value, ApiError>,
                ) -> Result<T, ApiError> {
                    res.and_then(|v| {
                        serde_json::from_value(v)
                            .map_err(|e| ApiError::new(e.to_string(), None, None))
                    })
                }
                let cached_memory = memory_raw.as_ref().ok().cloned();
                let cached_work = work_raw.as_ref().ok().cloned();
                let cached_people = people_raw.as_ref().ok().cloned();
                let cached_held = held_raw.as_ref().and_then(|r| r.as_ref().ok().cloned());
                let fetch = DetailFetch {
                    memory: decode(memory_raw),
                    work: decode(work_raw),
                    people: decode(people_raw),
                    held: held_raw.map(decode),
                };
                if let Some(identity) = req_identity
                    && view.last_server_identity.as_ref() == Some(&identity)
                    && (cached_memory.is_some()
                        || cached_work.is_some()
                        || cached_people.is_some()
                        || cached_held.is_some())
                {
                    let rt = view.app_state.read(cx).runtime().clone();
                    let channel_id = id.clone();
                    crate::client::app_cache::update_social(&identity, rt.handle(), |cache| {
                        cache.update_channel_detail(&channel_id, |entry| {
                            if let Some(v) = cached_memory {
                                entry.memory = Some(v);
                            }
                            if let Some(v) = cached_work {
                                entry.work = Some(v);
                            }
                            if let Some(v) = cached_people {
                                entry.people = Some(v);
                            }
                            if let Some(v) = cached_held {
                                entry.held = Some(v);
                            }
                        });
                    });
                }
                let detail = match &mut view.detail {
                    Some(detail) if detail.channel_id == id => detail,
                    slot => slot.insert(Detail::new(id)),
                };
                merge(&mut detail.memory, fetch.memory);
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
        self.picked = Some(id.clone());
        self.action_error = None;
        self.detail = None;
        let identity = self.last_server_identity.clone();
        self.hydrate_detail_from_cache(identity.as_ref(), &id);
        if let Some(identity) = identity {
            let rt = self.app_state.read(cx).runtime().clone();
            let picked = id;
            crate::client::app_cache::update_social(&identity, rt.handle(), |cache| {
                cache.picked_channel = Some(picked);
            });
        }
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
        let generation = self.last_connection_generation;
        let channel_id = id.to_owned();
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
                if view.last_connection_generation != generation {
                    return;
                }
                let still_selected = view
                    .selected()
                    .is_some_and(|channel| channel.id == channel_id);
                view.saving = false;
                match result {
                    Ok(updated) => {
                        if let Some(Ok(list)) = view.channels.as_mut() {
                            model::replace_channel(list, updated);
                        }
                        // Saved notes come back trimmed: refill the field from them. A state
                        // change leaves unsaved notes being typed alone.
                        if still_selected && change.refills_notes() {
                            view.notes_channel = None;
                        }
                    }
                    Err(err) if still_selected => view.action_error = Some(err.message),
                    Err(_) => {}
                }
                view.reload(cx);
                view.reload_detail(cx);
                view.app_state.update(cx, |s, cx| s.refresh_work(cx));
            },
        );
    }

    fn step(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let ids = model::shown_order(self.list());
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let current = self.selected().map(|c| c.id.clone());
        match model::step_selection(&refs, current.as_deref(), key) {
            Some(next) => {
                // Rows sit beside their stack labels in the scroll, so count those too.
                let row = list_sections(self.list())
                    .iter()
                    .flat_map(|section| {
                        section
                            .label
                            .map(|_| None)
                            .into_iter()
                            .chain(section.channels.iter().map(|c| Some(c.id.as_str())))
                    })
                    .position(|row| row == Some(ids[next].as_str()));
                self.pick(ids[next].clone(), cx);
                if let Some(row) = row {
                    self.list_scroll.scroll_to_item(row);
                }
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
                "Block Chat",
                move |view, cx| view.send(&id, ChannelChange::State, state_body(next), cx),
                window,
                cx,
            );
        } else {
            self.send(&id, ChannelChange::State, state_body(next), cx);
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
    theme::confirm_dialog(
        theme::Confirm {
            title: title.into(),
            body: body.into(),
            action: ok_label.into(),
            destructive: true,
        },
        move |_, cx| {
            let on_ok = on_ok.clone();
            view.update(cx, |this, cx| on_ok(this, cx));
        },
        window,
        cx,
    );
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
    div().type_size(size).text_color(color).child(value.into())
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
                .gap_2()
                .items_center()
                .child(detail_heading(label, rush))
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
    theme::section_error(
        message,
        theme::retry_button(id).on_click(cx.listener(|this, _, _, cx| this.retry_detail(cx))),
        rush,
    )
    .into_any_element()
}

/// A round initial avatar for a person, or a bot that is gone (mock `.ch-seat.person`).
fn initial_avatar(initial: String, size: f32, rush: &RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(size))
        .rounded_full()
        .bg(rush.fill)
        .flex()
        .items_center()
        .justify_center()
        .type_size(if size < 24.0 { px(10.0) } else { TYPE_MICRO })
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_muted)
        .child(initial)
        .into_any_element()
}

/// A row of the panel's "In This Chat" box (mock `.ch-seat`): the face, the name with any
/// handle after it on the same line, and the role on the right. Rows are read-only, so they
/// have no hover fill.
fn panel_row(
    leading: AnyElement,
    name: String,
    handle: Option<String>,
    role: String,
    rush: &RushTheme,
) -> AnyElement {
    let mut text = name;
    let mut highlights = Vec::new();
    if let Some(handle) = handle {
        text.push(' ');
        let start = text.len();
        text.push_str(&handle);
        highlights.push((
            start..text.len(),
            HighlightStyle {
                color: Some(rush.text_subtle),
                ..Default::default()
            },
        ));
    }
    h_flex()
        .w_full()
        .h(px(PANEL_ROW_HEIGHT))
        .px(px(INSPECTOR_ROW_PAD_X))
        .gap_2p5()
        .items_center()
        .child(leading)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child(StyledText::new(text).with_highlights(highlights)),
        )
        .child(
            div()
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(role),
        )
        .into_any_element()
}

/// A quiet line inside a panel box.
fn panel_note(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .px(px(INSPECTOR_ROW_PAD_X))
        .py_2p5()
        .child(line(text, TYPE_MICRO, rush.text_muted))
        .into_any_element()
}

/// A section's rows. They reach past the section by their own inset, so what they show lines up
/// with its heading and only their hover fill stands out.
fn stack(rows: impl IntoIterator<Item = AnyElement>) -> gpui::Div {
    v_flex().mx(px(-STACK_PAD_X)).children(rows)
}

/// A stack's quiet line, for an empty or still-loading section.
fn stack_note(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    line(text, TYPE_SECONDARY, rush.text_muted).into_any_element()
}

/// A stack's label in the channel list (as the Board's sidebar labels its bots).
fn list_label(label: &'static str, rush: &RushTheme) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .h(px(28.0))
        .pt_2()
        .pl(px(9.0))
        .items_center()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(label)
        .into_any_element()
}

impl ChannelsView {
    fn render_list(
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
        // Pending chats stack under "To Review", the rest under "Chats"; labels and rows are
        // the scroll's direct children so the arrow keys can scroll a row into view.
        let mut items: Vec<AnyElement> = Vec::new();
        // The first load holds a few rows' shapes while the server is on its way.
        if self.channels.is_none() && self.app_state.read(cx).awaiting_first_answer(false) {
            items.extend((0..LIST_SKELETON_ROWS).map(|n| {
                theme::skeleton_row(
                    "channels-row-skeleton",
                    n,
                    Some(px(LIST_AVATAR)),
                    theme::TYPE_BODY,
                    Some(TYPE_MICRO),
                    rush,
                    cx,
                )
                .flex_shrink_0()
                .px_2()
                .py(px(7.0))
                .gap_2p5()
                .into_any_element()
            }));
        }
        for section in list_sections(self.list()) {
            if let Some(label) = section.label {
                items.push(list_label(label, rush));
            }
            for channel in section.channels {
                items.push(self.list_row(channel, selected, focused, rush, cx));
            }
        }

        let header = window_drag(h_flex().id("channels-list-header"))
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(row_start(px(16.0), self.app_state.read(cx), window))
            .pr_4()
            .gap_2()
            .items_center()
            .child(
                crate::theme::toolbar_title(div())
                    .text_color(rush.text)
                    .child("Channels"),
            )
            .when_some(count, |this, n| {
                this.child(
                    line(n.to_string(), TYPE_MICRO, rush.text_subtle)
                        .relative()
                        .top(px(1.0)),
                )
            });

        // One tab stop for the whole list; ↑/↓/Home/End open the previous/next channel.
        v_flex()
            .w(px(LIST_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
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
                    .flex()
                    .flex_col()
                    .px_2()
                    .pb_3()
                    .children(items)
                    .vertical_scrollbar(&self.list_scroll),
            )
            .into_any_element()
    }

    /// A list row: the kind's mark, the title with a paused or blocked state beside it, and one
    /// line under it (waiting messages in the attention colour, else the headline).
    fn list_row(
        &self,
        channel: &Channel,
        selected: Option<&str>,
        focused: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_selected = selected == Some(channel.id.as_str());
        let id = channel.id.clone();
        let meta = channel.list_meta();
        let logo = crate::brand_logos::render_provider_logo(&channel.platform, 14.0, cx);
        let avatar = div()
            .relative()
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
                KindMark::Group => {
                    this.child(Icon::new(KitIcon::Users).size(crate::theme::ICON_MD))
                }
                KindMark::Topic => this.child(Icon::new(KitIcon::Hash).size(crate::theme::ICON_MD)),
                KindMark::Initial(letter) => this
                    .type_size(TYPE_SECONDARY)
                    .font_weight(FontWeight::MEDIUM)
                    .child(letter),
            })
            // The platform's logo on the mark, named on hover.
            .when_some(logo, |avatar, logo| {
                let platform = model::platform_label(&channel.platform).to_owned();
                avatar.child(
                    div()
                        .id(SharedString::from(format!(
                            "channel-platform-{}",
                            channel.id
                        )))
                        .absolute()
                        .right(px(-3.0))
                        .bottom(px(-3.0))
                        .rounded_full()
                        .p(px(1.0))
                        .bg(rush.canvas)
                        .child(logo)
                        .tooltip(move |window, cx| {
                            Tooltip::new(platform.clone()).build(window, cx)
                        }),
                )
            });
        let row = h_flex()
            .id(SharedString::from(format!("channel-row-{}", channel.id)))
            .w_full()
            .flex_shrink_0()
            .px_2()
            .py(px(7.0))
            .gap_2p5()
            .items_center()
            .border_1()
            // Keyboard focus shows on the selected row only, not around the whole list.
            .border_color(if is_selected && focused {
                rush.focus_edge()
            } else {
                gpui::transparent_black()
            });
        theme::pick_row(row, is_selected, rush)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.list_focus, cx);
                this.pick(id.clone(), cx)
            }))
            .child(avatar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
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
                                    .type_size(theme::TYPE_BODY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(channel.display_title()),
                            )
                            .when(channel.state.named_on_row(), |this| {
                                this.child(state_mark(channel.state, rush))
                            }),
                    )
                    .when(!meta.text.is_empty(), |column| {
                        column.child(
                            div()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(if meta.waiting {
                                    rush.attention
                                } else {
                                    rush.text_muted
                                })
                                .child(meta.text),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_header(
        &self,
        channel: &Channel,
        padding: gpui::Pixels,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let state_menu = crate::theme::toolbar_button("channel-state", rush)
            .disabled(self.saving)
            .child(crate::theme::menu_label(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(dot(tone_color(channel.state.tone(), rush)))
                    .child(channel.state.label()),
                rush,
            ))
            .dropdown_menu({
                let current = channel.state;
                move |menu, _, _| {
                    ChannelState::ALL
                        .iter()
                        .fold(menu.min_w(px(150.0)), |menu, state| {
                            let entity = entity.clone();
                            let state = *state;
                            menu.item(
                                MenuItem::new(state.label())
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
        let heading = h_flex()
            .w_full()
            .max_w(px(CENTRE_MAX_WIDTH))
            .mx_auto()
            .gap_2()
            .items_center()
            .child(
                match crate::brand_logos::render_provider_logo(&channel.platform, 18.0, cx) {
                    Some(logo) => {
                        let platform = model::platform_label(&channel.platform).to_owned();
                        div()
                            .id("channel-platform")
                            .flex_shrink_0()
                            .child(logo)
                            .tooltip(move |window, cx| {
                                Tooltip::new(platform.clone()).build(window, cx)
                            })
                            .into_any_element()
                    }
                    None => line(
                        model::platform_label(&channel.platform).to_owned(),
                        TYPE_MICRO,
                        rush.text_subtle,
                    )
                    .into_any_element(),
                },
            )
            .child(
                crate::theme::toolbar_title(div())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .child(channel.display_title()),
            )
            .child(state_menu);
        window_drag(h_flex().id("channel-header"))
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px(padding)
            .items_center()
            .child(heading)
            .into_any_element()
    }

    /// What the chat's bots keep in mind about it, one section per kind of item: what the chat
    /// is about (or why there is nothing to show) first, the other kinds after. Hidden while
    /// the chat is pending: no bot has spoken there yet.
    fn render_memory(
        &self,
        channel: &Channel,
        detail: &Detail,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Vec<AnyElement>) {
        const LABEL: &str = "What the Bots Remember";
        if channel.state == ChannelState::Pending {
            return (None, Vec::new());
        }
        let memory = match &detail.memory {
            None => return (None, Vec::new()),
            Some(Err(_)) => {
                let failed = centre_section(
                    LABEL,
                    None,
                    section_error(
                        "channel-memory-retry",
                        "Couldn't load what the bots remember.",
                        rush,
                        cx,
                    ),
                    rush,
                );
                return (Some(failed), Vec::new());
            }
            Some(Ok(memory)) => memory,
        };
        let sections = model::memory_sections(&memory.items);
        if sections.is_empty() {
            let empty = centre_section(
                LABEL,
                None,
                stack_note(
                    "Nothing yet. The bots note what matters here as the chat goes on.",
                    rush,
                ),
                rush,
            );
            return (Some(empty), Vec::new());
        }
        let agents = self.app_state.read(cx).agents.clone();
        let now = chrono::Local::now();
        let mut about = None;
        let mut rest = Vec::new();
        for (kind, items) in sections {
            let note = (kind == MemoryKind::Instruction)
                .then(|| "Given in the chat by you or staff".to_owned());
            let rows = items
                .into_iter()
                .map(|item| memory_row(item, &agents, &now, rush, cx));
            let section = centre_section(kind.label(), note, stack(rows), rush);
            match kind {
                MemoryKind::About => about = Some(section),
                _ => rest.push(section),
            }
        }
        (about, rest)
    }

    fn render_work(
        &self,
        detail: &Detail,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const LABEL: &str = "Started from This Chat";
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
        Some(centre_section(LABEL, None, stack(rows), rush))
    }

    fn render_held(&self, detail: &Detail, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        const LABEL: &str = "Waiting Messages";
        let messages = match &detail.held {
            None => {
                return centre_section(
                    LABEL,
                    None,
                    theme::loading_line("Loading messages…", rush).into_any_element(),
                    rush,
                );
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
                stack_note("No messages are waiting.", rush),
                rush,
            );
        }
        let now = chrono::Local::now();
        // One stack; messages one person sent in a row share their name and time.
        let rows = held_groups(&held).into_iter().map(|group| {
            v_flex()
                .w_full()
                .gap_1()
                .px(px(STACK_PAD_X))
                .py_2p5()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(group.sender.to_owned()),
                        )
                        .child(line(
                            crate::models::brain::format_when(group.created_at, &now),
                            TYPE_MICRO,
                            rush.text_subtle,
                        )),
                )
                // Plain text, never markup: the text came from an outside chat.
                .children(group.texts.into_iter().map(|text| {
                    div()
                        .w_full()
                        .prose_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(text.to_owned())
                }))
                .into_any_element()
        });
        centre_section(LABEL, None, stack(rows), rush)
    }

    /// The channel overview stays above the scrolling review. Pending chats lead with held messages.
    fn render_centre(
        &self,
        channel: &Channel,
        stacked: bool,
        padding: gpui::Pixels,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut sections: Vec<AnyElement> = Vec::new();
        if channel.state == ChannelState::Pending {
            sections.push(div().type_size(TYPE_SECONDARY).text_color(rush.text_muted)
                .child("Review this chat, then use the Pending menu to choose Active, Paused or Blocked.")
                .into_any_element());
        }
        let detail = self.detail.as_ref().filter(|d| d.channel_id == channel.id);
        match detail {
            None => sections
                .push(theme::loading_line("Loading channel details…", rush).into_any_element()),
            Some(detail) if channel.state == ChannelState::Pending => {
                sections.push(self.render_held(detail, rush, cx));
                sections.extend(self.render_work(detail, rush, cx));
            }
            // What the chat is about, then what it started (and what needs the operator),
            // then the rest of what the bots remember.
            Some(detail) => {
                let (about, rest) = self.render_memory(channel, detail, rush, cx);
                sections.extend(about);
                sections.extend(self.render_work(detail, rush, cx));
                sections.extend(rest);
            }
        }
        sections.push(self.render_rules(channel, rush, cx));
        if stacked {
            sections.extend(self.render_panel_sections(channel, rush, cx));
        }
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_header(channel, padding, rush, cx))
            .when_some(self.action_error.as_deref(), |page, err| {
                page.child(
                    div().px(padding).pb_2().child(
                        error_line(&theme::plain_reason(err), rush)
                            .max_w(px(CENTRE_MAX_WIDTH))
                            .mx_auto(),
                    ),
                )
            })
            .child(
                div()
                    .id("channel-detail")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_scroll)
                    .child(
                        div().w_full().p(padding).child(
                            v_flex()
                                .w_full()
                                .max_w(px(CENTRE_MAX_WIDTH))
                                .mx_auto()
                                .gap_5()
                                .children(sections),
                        ),
                    )
                    .vertical_scrollbar(&self.detail_scroll),
            )
            .into_any_element()
    }

    /// Who is in the chat: the panel's section, also stacked under the chat
    /// when narrow. The seated bots and the people who wrote share one box, bots first.
    fn render_panel_sections(
        &self,
        channel: &Channel,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let agents = self.app_state.read(cx).agents.clone();
        let mut members: Vec<AnyElement> = if channel.seats.is_empty() {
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
        match people {
            None => members.push(panel_note("Loading people…", rush)),
            Some(Err(_)) => members.push(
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
            ),
            Some(Ok(list)) if list.is_empty() => {
                members.push(panel_note("Nobody has written here yet.", rush))
            }
            Some(Ok(list)) => members.extend(people_rows(list).into_iter().map(|row| {
                panel_row(
                    initial_avatar(row.initial, PANEL_AVATAR, rush),
                    row.name,
                    None,
                    row.role,
                    rush,
                )
            })),
        }

        vec![inspector_section(
            "In This Chat",
            v_flex().w_full().children(members),
            *rush,
        )]
    }

    /// The operator's rules for the bots in this chat (the notes in each channel card).
    fn render_rules(
        &self,
        channel: &Channel,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The count shows near the limit and Save once the notes changed.
        let notes_count = self.notes_draft.chars().count();
        let notes_changed = model::notes_dirty(&self.notes_draft, &channel.notes);
        let over = notes_count > NOTES_MAX_CHARS;
        let show_count = notes_count_shown(notes_count);
        let notes = v_flex()
            .w_full()
            .gap_2()
            .child(field_area(&self.notes_input, rush))
            .when(show_count || notes_changed, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .px(px(2.0))
                        .gap_3()
                        .items_center()
                        .when(show_count, |this| {
                            this.child(line(
                                format!("{notes_count} / {NOTES_MAX_CHARS}"),
                                TYPE_MICRO,
                                if over { rush.danger } else { rush.text_subtle },
                            ))
                        })
                        .child(div().flex_1())
                        .when(notes_changed, |this| {
                            this.child(
                                secondary_button("channel-save-notes")
                                    .label("Save Notes")
                                    .disabled(self.saving || over)
                                    .on_click(cx.listener(|this, _, _, cx| this.save_notes(cx))),
                            )
                        }),
                )
            });

        centre_section("Rules for the Bots", None, notes, rush)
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
            .child(v_flex().w_full().p_4().gap_5().children(sections))
            .vertical_scrollbar(&self.panel_scroll)
            .into_any_element()
    }

    /// The work area when there is no chat to show: loading, an error, or no chats yet.
    fn render_status(
        &self,
        padding: gpui::Pixels,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let ready = state.server_status.is_ready();
        let body = match &self.channels {
            // The list's skeleton rows carry the first load; the work area waits empty.
            None if state.awaiting_first_answer(false) => div().into_any_element(),
            None => theme::loading_line("Waiting for the server…", rush).into_any_element(),
            Some(Err(err)) => theme::notice(
                "Couldn't load Channels",
                theme::plain_reason(err),
                Some(
                    theme::retry_button("channels-retry")
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.channels = None;
                            this.reload(cx);
                        }))
                        .into_any_element(),
                ),
                rush,
            )
            .into_any_element(),
            Some(Ok(list)) if list.is_empty() => {
                theme::notice(EMPTY_TITLE, EMPTY_BODY, None, rush).into_any_element()
            }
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
                .child(div().flex_1().min_h_0().p(padding).child(body))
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

fn time_label(time: &str, rush: &RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(time.to_owned())
        .into_any_element()
}

/// A memory item in its stack: the face of the bot that last wrote it, the item, and when.
fn memory_row<Tz: chrono::TimeZone>(
    item: &MemoryItem,
    agents: &[AgentSummary],
    now: &chrono::DateTime<Tz>,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement
where
    Tz::Offset: std::fmt::Display,
{
    let name = item.written_by_name.as_deref().unwrap_or_default();
    let face = match item.written_by.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => Some(render_bot_avatar(
            agents.iter().find(|a| a.id == id),
            id,
            ROW_MARK,
            cx,
        )),
        None if !name.trim().is_empty() => {
            Some(initial_avatar(model::initial(name), ROW_MARK, rush))
        }
        None => None,
    };
    h_flex()
        .w_full()
        .px(px(STACK_PAD_X))
        .py(px(10.0))
        .gap_2p5()
        .items_start()
        .child(
            div()
                .flex_shrink_0()
                .size(px(ROW_MARK))
                .when_some(face, |this, face| this.child(face)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .prose_size(TYPE_SECONDARY)
                .text_color(rush.text)
                // Written by the bots from outside text: plain, never markup.
                .child(item.text.trim().to_owned()),
        )
        .child(time_label(
            &crate::models::brain::format_when(&item.updated_at, now),
            rush,
        ))
        .into_any_element()
}

/// A row of what the chat started (mock `.ch-out`) in its stack: kind icon, title over the
/// bot, status, and a chevron when it opens somewhere.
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
    let status = h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .items_center()
        .type_size(TYPE_MICRO)
        .map(|this| match tone {
            ChipTone::NeedsYou => this
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.attention)
                .child(dot(rush.attention_fill)),
            ChipTone::Board(tone) => this
                .text_color(rush.text_muted)
                .child(board_dot(tone, *rush)),
        })
        .child(label);
    let link = item.link();
    h_flex()
        .id(("channel-work", index))
        .rounded(theme::RADIUS_MD)
        .w_full()
        .px(px(STACK_PAD_X))
        .py_2()
        .gap_2p5()
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .size(px(ROW_MARK))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(icon)
                        .size(crate::theme::ICON_LG)
                        .text_color(rush.icon),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(item.title.clone()),
                )
                .child(line(item.byline().to_owned(), TYPE_MICRO, rush.text_subtle)),
        )
        .child(status)
        .map(|this| {
            let Some(link) = link else {
                return this.into_any_element();
            };
            this.cursor_pointer()
                .smooth()
                .hover_bg(rush.fill)
                .active_bg(rush.selection)
                .on_click(cx.listener(move |this, _, _, cx| this.open_work(&link, cx)))
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size(crate::theme::ICON_MD)
                        .text_color(rush.icon),
                )
                .into_any_element()
        })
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

        let list = self.render_list(
            selected.as_ref().map(|c| c.id.as_str()),
            window.last_input_was_keyboard() && self.list_focus.is_focused(window),
            &rush,
            window,
            cx,
        );
        let padding = crate::theme::page_content_padding(window);
        let beside_list = f32::from(window.viewport_size().width)
            - f32::from(crate::shell::app_sidebar_width(self.app_state.read(cx)))
            - LIST_WIDTH;
        let stacked = beside_list < PANEL_DOCK_MIN;
        let content = match (self.render_status(padding, &rush, cx), selected) {
            (Some(status), _) => status,
            (None, Some(channel)) => h_flex()
                .size_full()
                .child(self.render_centre(&channel, stacked, padding, &rush, cx))
                .when(!stacked, |this| {
                    this.child(self.render_panel(&channel, &rush, cx))
                })
                .into_any_element(),
            (None, None) => div().into_any_element(),
        };

        let body = h_flex()
            .size_full()
            .child(list)
            .child(div().relative().flex_1().min_w_0().h_full().child(content))
            .into_any_element();
        h_flex()
            .id("channels")
            .size_full()
            .child(crate::shell::work_area(body, rush))
    }
}
