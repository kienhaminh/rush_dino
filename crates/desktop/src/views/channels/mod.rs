//! Channels page (web `ChannelsPage`, rail **Channels**): review the outside chats the bots
//! meet on Telegram, through the operator-only channel routes. Rules live in [`model`].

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

    /// `{"channels": [...] | "error": "...", "messages": [...], "picked": "<id>", "notes": "..."}`;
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
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, KeyDownEvent,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _, h_flex,
    input::{InputEvent, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex,
};
use reqwest::Method;
use serde_json::Value;

use crate::client::ApiError;
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, TYPE_TITLE, destructive_button, primary_button, secondary_button,
};
use crate::views::routines::model::format_stamp;

use self::model::{
    Channel, ChannelChange, ChannelMessage, ChannelState, EMPTY_BODY, EMPTY_TITLE, NOTES_MAX_CHARS,
    NOTES_PLACEHOLDER, PENDING_BANNER, PRIVACY_HINT, ParticipantRole, SeatRole, Tone, notes_body,
    participant_needs_confirmation, role_body, selected_channel, state_body,
    state_needs_confirmation, visible_messages,
};

/// Web `refetchInterval`s: the list every 5 s, the open transcript every 4 s.
const LIST_REFRESH: Duration = Duration::from_secs(5);
const MESSAGES_REFRESH: Duration = Duration::from_secs(4);
const PAGE_PAD_X: f32 = 20.0;
const LIST_WIDTH: f32 = 280.0;
const DETAIL_MAX_WIDTH: f32 = 768.0;

pub struct ChannelsView {
    app_state: Entity<AppState>,
    channels: Option<Result<Vec<Channel>, String>>,
    loading: bool,
    picked: Option<String>,
    /// The open channel's transcript, keyed by its channel id.
    messages: Option<(String, Result<Vec<ChannelMessage>, String>)>,
    messages_loading: bool,
    notes_input: Entity<TextareaState>,
    /// Channel whose saved notes the input was last filled from.
    notes_channel: Option<String>,
    notes_draft: String,
    saving: bool,
    action_error: Option<String>,
    /// A failed participant role change, shown under Recent messages.
    participant_error: Option<String>,
    /// Bumped by every list read and every change, so an older answer never redraws.
    list_generation: u64,
    /// Bumped by every transcript read and every channel switch.
    messages_generation: u64,
    list_focus: FocusHandle,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    last_connection_generation: u64,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChannelsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let notes_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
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
                (s.connection_generation, s.active_section == NavSection::Channels)
            };
            let prev_gen = this.last_connection_generation;
            if next_gen != prev_gen {
                this.last_connection_generation = next_gen;
                this.channels = None;
                this.picked = None;
                this.messages = None;
                this.loading = false;
                this.messages_loading = false;
                this.notes_channel = None;
                this.notes_draft.clear();
                this.action_error = None;
                this.participant_error = None;
                this.list_generation = this.list_generation.wrapping_add(1);
                this.messages_generation = this.messages_generation.wrapping_add(1);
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
            messages: None,
            messages_loading: false,
            notes_input,
            notes_channel: None,
            notes_draft: String::new(),
            saving: false,
            action_error: None,
            participant_error: None,
            list_generation: 0,
            messages_generation: 0,
            list_focus: cx.focus_handle().tab_stop(true),
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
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
                    cx.background_executor().timer(MESSAGES_REFRESH).await;
                    let alive = this.update(cx, |view, cx| {
                        if view.visible(cx) && !view.messages_loading {
                            view.reload_messages(cx);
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
        let selected = self
            .channels
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|list| selected_channel(list, self.picked.as_deref()))
            .map(|c| c.id.clone());
        if let Some(id) = selected {
            let messages = match fixture.get("messagesError").and_then(Value::as_str) {
                Some(err) => Err(err.to_owned()),
                None => Ok(fixture
                    .get("messages")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default()),
            };
            self.messages = Some((id, messages));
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
                        view.channels = Some(Ok(list));
                        let after = view.selected().map(|c| c.id.clone());
                        // First load, or the open channel disappeared: show the new one's
                        // transcript now, not on the next tick.
                        if before != after || view.messages.is_none() {
                            view.messages = None;
                            view.reload_messages(cx);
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

    /// Always sends a fresh read for the channel on screen; an answer for an older read or
    /// another channel is dropped.
    fn reload_messages(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected().map(|c| c.id.clone()) else {
            return;
        };
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.messages_loading = true;
        self.messages_generation += 1;
        let generation = self.messages_generation;
        let path = model::messages_path(&id);
        self.run(
            cx,
            async move { api.get::<Vec<ChannelMessage>>(&path).await },
            move |view, result, _| {
                let shown = view.selected().map(|c| c.id.clone());
                if !model::read_applies(generation, view.messages_generation, &id, shown.as_deref()) {
                    return;
                }
                view.messages_loading = false;
                let keep_old = result.is_err()
                    && matches!(&view.messages, Some((old, Ok(_))) if *old == id);
                if !keep_old {
                    view.messages = Some((id, result.map_err(|e| e.message)));
                }
            },
        );
    }

    fn pick(&mut self, id: String, cx: &mut Context<Self>) {
        if self.picked.as_deref() == Some(id.as_str()) {
            return;
        }
        self.picked = Some(id);
        self.action_error = None;
        self.participant_error = None;
        self.messages = None;
        self.reload_messages(cx);
        cx.notify();
    }

    /// Sends one channel change. The channel the server returns replaces the shown one at
    /// once (any list read already in flight is dropped), then the list, transcript and
    /// attention items refresh.
    fn send(
        &mut self,
        change: ChannelChange,
        method: Method, path: String, body: Value, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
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
            async move { api.send_json::<Channel>(method, &path, Some(&body)).await },
            move |view, result, cx| {
                view.saving = false;
                match result {
                    Ok(updated) => {
                        if let Some(Ok(list)) = view.channels.as_mut() {
                            model::replace_channel(list, updated);
                        }
                        // Saved notes come back trimmed: refill the field from them. Any other
                        // change leaves unsaved notes being typed alone.
                        if change.refills_notes() {
                            view.notes_channel = None;
                        }
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
                view.reload(cx);
                view.reload_messages(cx);
                view.app_state.update(cx, |s, cx| s.refresh_work(cx));
            },
        );
    }

    /// A participant role change: its error shows under the transcript it came from.
    fn send_participant(&mut self, path: String, body: Value, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.participant_error = Some("The server is not connected.".to_owned());
            cx.notify();
            return;
        };
        self.saving = true;
        self.participant_error = None;
        cx.notify();
        self.run(
            cx,
            async move { api.send_json::<Value>(Method::PUT, &path, Some(&body)).await },
            |view, result, cx| {
                view.saving = false;
                if let Err(err) = result {
                    view.participant_error = Some(err.message);
                }
                view.reload_messages(cx);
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
        let path = model::channel_path(&channel.id);
        if state_needs_confirmation(channel.state, next) {
            let title = channel.display_title();
            confirm(
                cx.entity(),
                "Block this chat?",
                format!(
                    "Nobody will answer in {title} and its new messages are ignored until you change the state again."
                ),
                "Block chat",
                move |view, cx| view.send(ChannelChange::State, Method::PATCH, path.clone(), state_body(next), cx),
                window,
                cx,
            );
        } else {
            self.send(ChannelChange::State, Method::PATCH, path, state_body(next), cx);
        }
    }

    fn set_seat(&mut self, bot_id: &str, role: SeatRole, cx: &mut Context<Self>) {
        let Some(channel) = self.selected() else {
            return;
        };
        let path = model::seat_path(&channel.id, bot_id);
        self.send(ChannelChange::Seat, Method::PUT, path, role_body(role.as_str()), cx);
    }

    fn save_notes(&mut self, cx: &mut Context<Self>) {
        let Some(channel) = self.selected() else {
            return;
        };
        let path = model::channel_path(&channel.id);
        match notes_body(&self.notes_draft) {
            Ok(body) => {
                // The saved text becomes the baseline once the list refreshes.
                self.send(ChannelChange::Notes, Method::PATCH, path, body, cx);
            }
            Err(message) => {
                self.action_error = Some(message);
                cx.notify();
            }
        }
    }

    fn set_participant(
        &mut self,
        user_id: String,
        name: String,
        current: ParticipantRole,
        next: ParticipantRole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(channel) = self.selected() else {
            return;
        };
        if current == next {
            return;
        }
        let path = model::participant_path(&channel.platform, &user_id);
        if participant_needs_confirmation(current, next) {
            confirm(
                cx.entity(),
                "Block this person?",
                format!(
                    "The bots will ignore {name} in every chat on {}. You can change the role again later.",
                    model::platform_label(&channel.platform)
                ),
                "Block person",
                move |view, cx| view.send_participant(path.clone(), role_body(next.as_str()), cx),
                window,
                cx,
            );
        } else {
            self.send_participant(path, role_body(next.as_str()), cx);
        }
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
    window.open_dialog(cx, move |d, _, _| {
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
            .when(cfg!(feature = "visual-snapshot"), |d| {
                d.entrance(gpui_component::dialog::DialogEntrance::None)
            })
    });
}

fn tone_color(tone: Tone, rush: &RushTheme) -> Hsla {
    match tone {
        Tone::Positive => rush.success,
        Tone::Attention => rush.attention,
        Tone::Danger => rush.danger,
        Tone::Neutral => rush.text_subtle,
    }
}

fn line(value: impl Into<SharedString>, size: gpui::Pixels, color: Hsla) -> gpui::Div {
    div()
        .text_size(size)
        .line_height(px(if size == TYPE_MICRO { 16.0 } else { 18.0 }))
        .text_color(color)
        .child(value.into())
}

fn state_dot(state: ChannelState, rush: &RushTheme) -> AnyElement {
    let color = tone_color(state.tone(), rush);
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .items_center()
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .child(line(state.label(), TYPE_MICRO, rush.text_muted))
        .into_any_element()
}

fn pill(label: &'static str, color: Hsla, rush: &RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .px_1p5()
        .rounded(RADIUS_PILL)
        .border_1()
        .border_color(rush.hair)
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(color)
        .child(label)
        .into_any_element()
}

fn error_line(message: &str, rush: &RushTheme) -> AnyElement {
    h_flex()
        .gap_1p5()
        .items_start()
        .child(
            Icon::new(IconName::CircleX)
                .size(px(14.0))
                .text_color(rush.danger),
        )
        .child(line(message.to_owned(), TYPE_MICRO, rush.danger))
        .into_any_element()
}

fn section_title(title: &'static str, rush: &RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_SECONDARY)
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text)
        .child(title)
        .into_any_element()
}

impl ChannelsView {
    fn render_list(&self, selected: Option<&str>, focused: bool, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.list().iter().map(|channel| {
            let is_selected = selected == Some(channel.id.as_str());
            let id = channel.id.clone();
            v_flex()
                .id(SharedString::from(format!("channel-row-{}", channel.id)))
                .w_full()
                .px_2p5()
                .py_2()
                .gap_0p5()
                .rounded(RADIUS_MD)
                .border_1()
                // Keyboard focus shows on the selected row only, not around the whole column.
                .border_color(if is_selected && focused {
                    rush.accent
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .when(is_selected, |this| this.bg(rush.fill))
                .when(!is_selected, |this| this.hover(|s| s.bg(rush.fill)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.list_focus, cx);
                    this.pick(id.clone(), cx)
                }))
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
                                .text_size(TYPE_SECONDARY)
                                .line_height(px(18.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(channel.display_title()),
                        )
                        .child(state_dot(channel.state, rush)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_muted)
                        .child(channel.list_line()),
                )
        });
        // One tab stop for the whole list; ↑/↓/Home/End open the previous/next channel.
        v_flex()
            .id("channels-list")
            .track_focus(&self.list_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.step(event.keystroke.key.as_str(), cx) {
                    cx.stop_propagation();
                }
            }))
            .w(px(LIST_WIDTH))
            .flex_shrink_0()
            .h_full()
            .gap_1()
            .pb_5()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .vertical_scrollbar(&self.list_scroll)
            .children(rows)
            .into_any_element()
    }

    fn render_detail(&self, channel: &Channel, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let locked = self.saving;

        let state_menu = secondary_button("channel-state")
            .small()
            .label(channel.state.label())
            .icon(IconName::ChevronDown)
            .disabled(locked)
            .dropdown_menu({
                let entity = entity.clone();
                let current = channel.state;
                move |menu, _, _| {
                    ChannelState::ALL.iter().fold(menu.min_w(px(150.0)), |menu, state| {
                        let entity = entity.clone();
                        let state = *state;
                        menu.item(
                            PopupMenuItem::new(state.label())
                                .checked(state == current)
                                .on_click(move |_, window, cx| {
                                    entity.update(cx, |this, cx| this.set_state(state, window, cx));
                                }),
                        )
                    })
                }
            });

        let header = h_flex()
            .w_full()
            .gap_3()
            .items_start()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_TITLE)
                            .line_height(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(channel.display_title()),
                    )
                    .child(line(channel.place_line(), TYPE_MICRO, rush.text_muted)),
            )
            .child(state_menu);

        let seats = channel.seats.iter().map(|seat| {
            let bot_id = seat.bot_id.clone();
            let role_menu = secondary_button(SharedString::from(format!("channel-seat-{}", seat.bot_id)))
                .small()
                .label(seat.role.label())
                .icon(IconName::ChevronDown)
                .disabled(locked)
                .dropdown_menu({
                    let entity = entity.clone();
                    let current = seat.role;
                    move |menu, _, _| {
                        SeatRole::ALL.iter().fold(menu.min_w(px(140.0)), |menu, role| {
                            let entity = entity.clone();
                            let role = *role;
                            let bot_id = bot_id.clone();
                            menu.item(
                                PopupMenuItem::new(role.label())
                                    .checked(role == current)
                                    .on_click(move |_, _, cx| {
                                        if role != current {
                                            entity.update(cx, |this, cx| this.set_seat(&bot_id, role, cx));
                                        }
                                    }),
                            )
                        })
                    }
                });
            h_flex()
                .w_full()
                .gap_3()
                .items_center()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .child(div().truncate().text_color(rush.text).child(seat.bot_name.clone()))
                        .when_some(seat.account_username.clone(), |this, user| {
                            this.child(div().truncate().text_color(rush.text_muted).child(format!("@{user}")))
                        }),
                )
                .child(role_menu)
        });
        let seats_block = v_flex()
            .gap_2()
            .child(section_title("Bots in this chat", rush))
            .when(channel.seats.is_empty(), |this| {
                this.child(line("No bot is seated in this chat.", TYPE_MICRO, rush.text_muted))
            })
            .children(seats);

        let notes_count = self.notes_draft.chars().count();
        let notes_changed = model::notes_dirty(&self.notes_draft, &channel.notes);
        let notes_block = v_flex()
            .gap_2()
            .child(section_title("Notes for the bots", rush))
            .child(Textarea::new(&self.notes_input))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        secondary_button("channel-save-notes")
                            .small()
                            .label("Save notes")
                            .disabled(!notes_changed || locked || notes_count > NOTES_MAX_CHARS)
                            .on_click(cx.listener(|this, _, _, cx| this.save_notes(cx))),
                    )
                    .child(line(
                        format!("{notes_count} / {NOTES_MAX_CHARS}"),
                        TYPE_MICRO,
                        if notes_count > NOTES_MAX_CHARS { rush.danger } else { rush.text_subtle },
                    )),
            );

        v_flex()
            .w_full()
            .max_w(px(DETAIL_MAX_WIDTH))
            .gap_5()
            .pb_5()
            .child(header)
            .when(channel.state == ChannelState::Pending, |this| {
                this.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(RADIUS_MD)
                        .bg(rush.attention_surface)
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.attention)
                        .child(PENDING_BANNER),
                )
            })
            .when(channel.shows_privacy_hint(), |this| {
                this.child(line(PRIVACY_HINT, TYPE_MICRO, rush.text_muted))
            })
            .when_some(self.action_error.clone(), |this, err| this.child(error_line(&err, rush)))
            .child(seats_block)
            .child(notes_block)
            .child(self.render_transcript(channel, rush, cx))
            .into_any_element()
    }

    fn render_transcript(&self, channel: &Channel, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let block = v_flex()
            .gap_2()
            .child(section_title("Recent messages", rush))
            .when_some(self.participant_error.clone(), |this, err| this.child(error_line(&err, rush)));
        let messages = match &self.messages {
            Some((id, result)) if *id == channel.id => result,
            _ => {
                return block
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Spinner::new().small().color(rush.text_muted))
                            .child(line("Loading messages…", TYPE_MICRO, rush.text_muted)),
                    )
                    .into_any_element();
            }
        };
        let messages = match messages {
            Ok(list) => list,
            Err(err) => {
                return block
                    .child(error_line(&format!("Messages are unavailable: {err}"), rush))
                    .child(
                        h_flex().child(
                            secondary_button("channel-messages-retry")
                                .small()
                                .label("Try again")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.messages = None;
                                    this.reload_messages(cx);
                                })),
                        ),
                    )
                    .into_any_element();
            }
        };
        let shown = visible_messages(messages);
        if shown.is_empty() {
            return block
                .child(line("No messages yet.", TYPE_MICRO, rush.text_muted))
                .into_any_element();
        }
        let locked = self.saving;
        let rows = shown.into_iter().map(|message| {
            let author = message.author(channel).to_owned();
            let role_menu = message.settable_sender().map(|(user, current)| {
                let user = user.to_owned();
                let name = author.clone();
                secondary_button(SharedString::from(format!("channel-participant-{}", message.id)))
                    .xsmall()
                    .label(current.label())
                    .icon(IconName::ChevronDown)
                    .disabled(locked)
                    .dropdown_menu({
                        let entity = entity.clone();
                        move |menu, _, _| {
                            ParticipantRole::ALL.iter().fold(menu.min_w(px(140.0)), |menu, role| {
                                let entity = entity.clone();
                                let role = *role;
                                let user = user.clone();
                                let name = name.clone();
                                menu.item(
                                    PopupMenuItem::new(role.label())
                                        .checked(role == current)
                                        .on_click(move |_, window, cx| {
                                            let (user, name) = (user.clone(), name.clone());
                                            entity.update(cx, |this, cx| {
                                                this.set_participant(user, name, current, role, window, cx)
                                            });
                                        }),
                                )
                            })
                        }
                    })
            });
            v_flex()
                .w_full()
                .gap_1()
                .px_3()
                .py_2()
                .rounded(RADIUS_MD)
                .bg(rush.item)
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(author),
                        )
                        .when(role_menu.is_none(), |this| {
                            this.child(pill(message.role_badge(), rush.text_muted, rush))
                        })
                        .when_some(message.state_badge(), |this, (label, tone)| {
                            this.child(pill(label, tone_color(tone, rush), rush))
                        })
                        .child(line(format_stamp(&message.created_at), TYPE_MICRO, rush.text_subtle))
                        .when_some(role_menu, |this, menu| {
                            this.child(div().flex_1()).child(menu)
                        }),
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
                .when_some(message.error.clone(), |this, err| {
                    this.child(line(err, TYPE_MICRO, rush.text_muted))
                })
        });
        block.children(rows).into_any_element()
    }

    fn render_body(&mut self, window: &mut Window, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let ready = self.app_state.read(cx).server_status.is_ready();
        match &self.channels {
            None => {
                return h_flex()
                    .px(px(PAGE_PAD_X))
                    .pt_4()
                    .gap_2()
                    .items_center()
                    .child(Spinner::new().small().color(rush.text_muted))
                    .child(line(
                        if ready { "Loading channels…" } else { "Waiting for the server…" },
                        TYPE_SECONDARY,
                        rush.text_muted,
                    ))
                    .into_any_element();
            }
            Some(Err(err)) => {
                return v_flex()
                    .px(px(PAGE_PAD_X))
                    .pt_4()
                    .gap_2()
                    .child(error_line(&format!("Channels are unavailable: {err}"), rush))
                    .child(
                        h_flex().child(
                            primary_button("channels-retry")
                                .small()
                                .label("Try again")
                                .disabled(!ready)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.channels = None;
                                    this.reload(cx);
                                })),
                        ),
                    )
                    .into_any_element();
            }
            Some(Ok(list)) if list.is_empty() => {
                return v_flex()
                    .px(px(PAGE_PAD_X))
                    .pt_4()
                    .gap_1()
                    .max_w(px(560.0))
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(EMPTY_TITLE),
                    )
                    .child(line(EMPTY_BODY, TYPE_SECONDARY, rush.text_muted))
                    .into_any_element();
            }
            Some(Ok(_)) => {}
        }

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

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_4()
            .px(px(PAGE_PAD_X))
            .items_start()
            .child(self.render_list(
                selected.as_ref().map(|c| c.id.as_str()),
                self.list_focus.is_focused(window),
                rush,
                cx,
            ))
            .child(
                div()
                    .id("channel-detail")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_scroll)
                    .vertical_scrollbar(&self.detail_scroll)
                    .when_some(selected, |this, channel| {
                        this.child(self.render_detail(&channel, rush, cx))
                    }),
            )
            .into_any_element()
    }
}

impl Render for ChannelsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let body = self.render_body(window, &rush, cx);
        v_flex()
            .id("channels")
            .size_full()
            .bg(rush.canvas)
            .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
            .child(
                window_drag(h_flex().id("channels-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(crate::shell::LIGHTS_INSET)
                    .pr(px(PAGE_PAD_X))
                    .items_center()
                    .child(
                        div()
                            .text_size(TYPE_BODY)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Channels"),
                    ),
            )
            .child(body)
    }
}
