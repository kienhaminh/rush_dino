//! The panel under the menu bar icon: the last words with Dino and a box to go on, what waits for
//! the operator, who is at work, and what is left of each subscription.

use chrono::Utc;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, input::Escape, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::model::{self, Busy, Exchange};
use crate::app_menu::{
    CheckForUpdates, CloseWindow, GoBoard, GoBrain, GoChannels, GoHome, GoSpaces, NewConversation,
    OpenSettings, Quit,
};
use crate::client::dictation::DictationPhase;
use crate::models::{AgentSummary, ChatMessage, ChatRole};
use crate::state::{AppState, ServerStatus, SettingsSectionKind};
use crate::theme::{
    self, ActiveRushTheme as _, RADIUS_LG, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    TypeScale as _,
};
use crate::views::chat::message_row::message_clock_time;
use crate::views::chat::presence::{
    BotPresence, Work, render_presence_avatar, repaint_after, settle_presence,
};
use crate::views::chat::{group_bubble, parse_operator_message, renderable_message_markdown};
use crate::views::composer::{Composer, ComposerEvent, ComposerMessage};

/// Wide enough for a reply to read well, narrow enough to leave the work under it in sight.
pub const PANEL_WIDTH: Pixels = px(380.0);
/// The panel is never taller, however much there is to show.
const MAX_HEIGHT: Pixels = px(680.0);
/// Before the content has been laid out once.
pub(super) const FIRST_HEIGHT: Pixels = px(320.0);
/// The talk with Dino scrolls past this, so the box and the bots stay in sight.
const TALK_HEIGHT: Pixels = px(260.0);
/// Room under the box for its @ menu.
const MENU_ROOM: Pixels = px(290.0);
/// Around the chat box.
const SIDE: Pixels = px(12.0);
/// Where words, faces and buttons start and end.
const INSET: Pixels = px(16.0);
/// What a row under the pointer keeps from the panel's edge.
const ROW_SIDE: Pixels = px(8.0);
/// The sheet of glass turns around the chat box in step with the box's own corners.
pub const SHEET_RADIUS: Pixels = px(26.0);
const DINO_SIZE: f32 = 36.0;
const BOT_SIZE: f32 = 22.0;
const BOT_ROW: Pixels = px(32.0);
/// Resting bots stand in one line; the last place says how many more there are.
const RESTING_SHOWN: usize = 11;

/// A part of the panel that scrolls in its place, and shows where it goes on.
#[derive(Default)]
struct Scrolls {
    handle: ScrollHandle,
    left: Pixels,
}

impl Scrolls {
    /// Looks at how it was laid out; true when what shows that it goes on has to change.
    fn measured(&mut self) -> bool {
        let left = theme::left_below(&self.handle);
        std::mem::replace(&mut self.left, left) != left
    }

    /// Fades into the panel, or ends at a line: on glass there is no colour to fade into.
    fn goes_on(&self, on_glass: bool, rush: &RushTheme) -> Option<gpui::Div> {
        (self.left > px(0.0)).then(|| {
            if on_glass {
                div()
                    .absolute()
                    .left(INSET)
                    .right(INSET)
                    .bottom_0()
                    .h(px(1.0))
                    .bg(rush.hair2)
            } else {
                theme::fade_below(self.left, rush)
            }
        })
    }
}

pub struct PanelView {
    app_state: Entity<AppState>,
    composer: Entity<Composer>,
    /// It lies on a sheet of the system's glass and paints no ground of its own.
    on_glass: bool,
    /// Keeps Escape and the menu's shortcuts at work when no control has the keyboard.
    focus_handle: FocusHandle,
    window: gpui::AnyWindowHandle,
    placeholder: String,
    /// What the display leaves for the panel.
    room: Pixels,
    height: Pixels,
    talk: Scrolls,
    team: Scrolls,
    /// The messages last shown, to go to the newest when they change.
    shown: Vec<String>,
    /// What went wrong with the last message, until the next one.
    send_error: Option<String>,
    picking_files: bool,
    _subscriptions: Vec<Subscription>,
}

impl PanelView {
    pub fn new(
        app_state: Entity<AppState>,
        on_glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder(app_state.read(cx));
        let composer = cx.new(|cx| {
            Composer::new(
                app_state.clone(),
                "menu-bar-composer",
                placeholder.clone(),
                window,
                cx,
            )
            .hold_until_sent()
            .menu_below()
            .on_glass(on_glass)
        });
        let subscriptions = vec![
            cx.observe(&app_state, |_, _, cx| cx.notify()),
            cx.observe(&composer, |this, composer, cx| {
                this.follow_file_window(composer.read(cx).picking_files(), cx);
                cx.notify();
            }),
            cx.subscribe(&composer, |this, _, event: &ComposerEvent, cx| {
                if let ComposerEvent::Send(message) = event {
                    this.send(message.clone(), cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && !this.asks_for_microphone(cx) {
                    super::dismiss(cx);
                }
            }),
            window.observe_window_appearance(|window, cx| {
                theme::sync_system_appearance(Some(window), cx);
                super::fit(cx);
            }),
        ];
        Self {
            app_state,
            composer,
            on_glass,
            focus_handle: cx.focus_handle(),
            window: window.window_handle(),
            placeholder,
            room: MAX_HEIGHT,
            height: FIRST_HEIGHT,
            talk: Scrolls::default(),
            team: Scrolls::default(),
            shown: Vec::new(),
            send_error: None,
            picking_files: false,
            _subscriptions: subscriptions,
        }
    }

    /// How tall the content is, up to what the display has room for.
    pub fn height(&self) -> Pixels {
        self.height
    }

    /// About to show, with this much height left on the display.
    pub(super) fn opens(&mut self, room: Pixels, cx: &mut Context<Self>) {
        self.room = room;
        self.send_error = None;
        self.shown.clear();
        cx.notify();
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = if takes_messages(self.app_state.read(cx)) {
            self.composer.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        };
        window.focus(&handle, cx);
    }

    /// Out of sight, nothing goes on listening.
    pub(super) fn closes(&mut self, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.cancel_dictation(cx));
    }

    /// macOS asks whether RushDino may use the microphone in a window of its own, which takes the
    /// keyboard for a moment.
    fn asks_for_microphone(&self, cx: &App) -> bool {
        matches!(
            self.composer.read(cx).dictation_phase,
            DictationPhase::Checking | DictationPhase::Connecting
        )
    }

    fn follow_file_window(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.picking_files == open {
            return;
        }
        self.picking_files = open;
        if open {
            super::make_room(cx);
        } else {
            super::come_back(cx);
        }
    }

    fn send(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        self.send_error = None;
        let request_id = message.request_id.clone();
        let (view, composer, window) = (cx.weak_entity(), self.composer.clone(), self.window);
        self.app_state.update(cx, |state, cx| {
            state.send_to_dino(
                message,
                move |state, sent, cx| {
                    let error = (!sent)
                        .then(|| state.last_error.clone())
                        .flatten()
                        .map(|error| theme::plain_reason(&error));
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.send_error = error;
                            cx.notify();
                        });
                        let _ = window.update(cx, |_, window, cx| {
                            composer.update(cx, |composer, cx| {
                                composer.finish_send_for(&request_id, sent, window, cx);
                            });
                        });
                    });
                },
                cx,
            );
        });
    }

    /// The content was laid out this tall.
    fn measured(&mut self, height: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let (talk, team) = (self.talk.measured(), self.team.measured());
        if talk || team {
            let view = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
        if (f32::from(self.height) - f32::from(height)).abs() > 0.5 {
            self.height = height;
            super::fit(cx);
        }
    }

    fn header(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let dino = model::main_agent(state);
        let work = Work::main(state);
        let (presence, wake) = settle_presence("menu-bar-dino", BotPresence::of_main(state, dino));
        let step = state
            .conversation_state
            .as_ref()
            .and_then(|state| state.active_run.as_ref())
            .and_then(|run| run.current_step());
        let status = if state.server_status.is_ready() {
            presence.status_line_with_work(step, work, dino)
        } else {
            String::new()
        };
        let row = h_flex()
            .w_full()
            .flex_shrink_0()
            .px(INSET)
            .pt(INSET)
            .gap_2p5()
            .items_center()
            .child(render_presence_avatar(
                "menu-bar-dino",
                dino,
                "main",
                DINO_SIZE,
                presence,
                work,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        theme::toolbar_title(div())
                            .truncate()
                            .text_color(rush.text)
                            .child(model::main_name(state)),
                    )
                    .when(!status.is_empty(), |lines| {
                        lines.child(
                            div()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(if presence.needs_you() {
                                    rush.attention
                                } else {
                                    rush.text_muted
                                })
                                .child(status),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .child(
                        theme::round_icon(
                            "menu-bar-settings",
                            KitIcon::Settings,
                            "Settings",
                            &rush,
                        )
                        .on_click(opens_settings(&self.app_state)),
                    )
                    .child(
                        theme::round_icon(
                            "menu-bar-open-chat",
                            KitIcon::AppWindow,
                            "Open in RushDino",
                            &rush,
                        )
                        .on_click(opens_chat(&self.app_state, "main")),
                    ),
            )
            .into_any_element();
        repaint_after(wake, cx);
        row
    }

    /// What was asked last and what Dino said since, as the chat has it.
    fn talk(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        if !state.messages_loaded {
            return Some(talk_on_its_way(&rush, cx));
        }
        let messages = state.messages.clone();
        let exchange = model::exchange(&messages);
        let failed = state
            .conversation_state
            .as_ref()
            .and_then(|state| state.active_run.as_ref())
            .filter(|run| run.is_failed())
            .map(|run| match run.error.as_deref().map(str::trim) {
                Some(error) if !error.is_empty() => theme::plain_reason(error),
                _ => "The run failed.".to_owned(),
            });
        if exchange.is_empty() && failed.is_none() {
            return None;
        }
        let Exchange {
            before,
            asked,
            replies,
        } = exchange;
        let mut ids: Vec<String> = Vec::new();
        let mut said: Vec<AnyElement> = Vec::new();
        let mut last_time = None;
        for message in before.into_iter().chain(asked).chain(replies) {
            let time = message_clock_time(message.created_at.as_deref());
            // Said once, until the clock has moved on.
            let new_time = (time != last_time).then(|| time.clone()).flatten();
            said.push(if message.role == ChatRole::User {
                asked_bubble(message, new_time, &rush)
            } else {
                self.reply(message, new_time, &rush)
            });
            ids.push(message.id.clone());
            last_time = time;
        }
        said.extend(failed.map(|error| theme::error_line(&error, &rush).into_any_element()));
        if self.shown != ids {
            // A long reply is read from its first line, not from its last.
            self.talk.handle.scroll_to_top_of_item(said.len() - 1);
            self.shown = ids;
        }
        Some(
            div()
                .relative()
                .w_full()
                .flex_shrink_0()
                .child(
                    v_flex()
                        .id("menu-bar-talk")
                        .w_full()
                        .max_h(TALK_HEIGHT)
                        .overflow_y_scroll()
                        .track_scroll(&self.talk.handle)
                        .px(INSET)
                        .gap_3()
                        .children(said),
                )
                .children(self.talk.goes_on(self.on_glass, &rush))
                .into_any_element(),
        )
    }

    fn reply(&self, message: &ChatMessage, time: Option<String>, rush: &RushTheme) -> AnyElement {
        let app_state = self.app_state.clone();
        let words = renderable_message_markdown(message);
        let widgets = message
            .rich_content
            .as_ref()
            .map(|rich| rich.ui_widgets())
            .unwrap_or_default();
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .children(time.map(|time| said_at(time, rush)))
            .when(!words.is_empty(), |said| {
                let on_send = move |text: String, _: &mut Window, cx: &mut App| {
                    app_state.update(cx, |state, cx| state.send_to_main(text, |_, _, _| {}, cx));
                };
                said.child(group_bubble(
                    &message.id,
                    &words,
                    false,
                    std::rc::Rc::new(on_send),
                    *rush,
                ))
            })
            // What a bot drew to be used needs the room of the app.
            .children(widgets.into_iter().enumerate().map(|(index, widget)| {
                h_flex().child(
                    theme::secondary_button(SharedString::from(format!(
                        "menu-bar-widget-{}-{index}",
                        message.id
                    )))
                    .icon(KitIcon::AppWindow)
                    .label(widget.title)
                    .on_click(opens_chat(&self.app_state, "main")),
                )
            }))
            .into_any_element()
    }

    fn needs_you(&self, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        if state.needs_you.is_empty() {
            return None;
        }
        let now = Utc::now();
        let rows = state.needs_you.iter().enumerate().map(|(index, request)| {
            crate::shell::needs_you::render_row(
                &self.app_state,
                state,
                request,
                index,
                now,
                rush,
                cx,
            )
        });
        Some(
            section("Needs you", None, &rush)
                .children(rows)
                .into_any_element(),
        )
    }

    fn bots(&self, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let team = model::team(state, Utc::now());
        if team.is_empty() {
            return None;
        }
        let bot = |id: &str| state.agents.iter().find(|agent| agent.id == id);
        let quiet = team.busy.is_empty() && team.finished.is_empty();
        let mut rows: Vec<AnyElement> = Vec::new();
        for Busy { id, presence } in &team.busy {
            let Some(agent) = bot(id) else { continue };
            let status = presence.status_line_with_work(
                agent.current_step.as_deref(),
                Work::default(),
                Some(agent),
            );
            rows.push(bot_row(&self.app_state, agent, *presence, status, &rush));
        }
        for (id, when) in &team.finished {
            let Some(agent) = bot(id) else { continue };
            rows.push(bot_row(
                &self.app_state,
                agent,
                BotPresence::Idle,
                when.clone(),
                &rush,
            ));
        }
        let resting: Vec<&AgentSummary> = team.resting.iter().filter_map(|id| bot(id)).collect();
        if !resting.is_empty() {
            rows.push(resting_line(&self.app_state, &resting, &rush, cx));
        }
        let aside = quiet.then_some("All resting");
        Some(
            section("Bots", aside, &rush)
                .children(rows)
                .into_any_element(),
        )
    }

    /// What is left of each subscription, in one line.
    fn quota(&self, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let rings = crate::shell::quota::quota_rings(&self.app_state, rush, cx);
        (!rings.is_empty()).then(|| {
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(INSET)
                .items_center()
                .justify_between()
                .child(theme::section_label("Quota", &rush))
                .child(h_flex().gap(px(2.0)).children(rings))
                .into_any_element()
        })
    }

    /// In place of the chat box: why there is nobody to write to, and the way out of it.
    fn way_back(&self, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let app_state = self.app_state.clone();
        let opens = |id: &'static str, label: &'static str| {
            let app_state = self.app_state.clone();
            move |act: fn(&mut AppState, &mut Context<AppState>)| {
                theme::primary_button(id)
                    .label(label)
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, act);
                        super::show_app(cx);
                    })
                    .into_any_element()
            }
        };
        let (title, detail, action) = match &state.server_status {
            ServerStatus::Starting => {
                return Some(
                    div()
                        .px(INSET)
                        .child(theme::loading_line("Connecting…", &rush))
                        .into_any_element(),
                );
            }
            ServerStatus::Unconfigured => (
                "Not connected to a server",
                "Your bots live on a RushDino server. Choose one to talk to them.".to_owned(),
                opens("menu-bar-connect", "Connect…")(AppState::open_server_connect),
            ),
            ServerStatus::Error(error) => (
                "Can't reach the server",
                theme::plain_reason(error),
                theme::retry_button("menu-bar-retry")
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, |state, cx| state.retry_connect(cx));
                    })
                    .into_any_element(),
            ),
            ServerStatus::Stopped => (
                "Server stopped",
                "Dino can't answer until it runs again.".to_owned(),
                theme::secondary_button("menu-bar-reconnect")
                    .label("Reconnect")
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, |state, cx| state.retry_connect(cx));
                    })
                    .into_any_element(),
            ),
            ServerStatus::Ready(_) if state.server_gated() => (
                "Server needs an update",
                "It is older than this app.".to_owned(),
                opens("menu-bar-update", "Open RushDino")(|_, _| {}),
            ),
            ServerStatus::Ready(_) if state.needs_model_provider() => (
                "Connect a model to chat",
                "Sign in to OpenAI or Anthropic, or to a coding CLI like Claude Code or Codex."
                    .to_owned(),
                opens("menu-bar-provider", "Connect provider")(|state, cx| {
                    state.navigate_settings(SettingsSectionKind::Providers, cx);
                }),
            ),
            ServerStatus::Ready(_) => return None,
        };
        Some(
            v_flex()
                .w_full()
                .px(INSET)
                .gap_3()
                .items_start()
                .child(
                    v_flex()
                        .w_full()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_BODY)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(title),
                        )
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child(detail),
                        ),
                )
                .child(action)
                .into_any_element(),
        )
    }
}

/// Dino is there to be written to.
fn takes_messages(state: &AppState) -> bool {
    state.server_status.is_ready() && !state.server_gated() && !state.needs_model_provider()
}

fn placeholder(state: &AppState) -> String {
    format!("Message {}…", model::main_name(state))
}

fn opens_chat(
    app_state: &Entity<AppState>,
    bot: &str,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let (app_state, bot) = (app_state.clone(), bot.to_owned());
    move |_, _, cx| {
        app_state.update(cx, |state, cx| state.open_bot_chat(bot.clone(), cx));
        super::show_app(cx);
    }
}

fn opens_settings(
    app_state: &Entity<AppState>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let app_state = app_state.clone();
    move |_, _, cx| {
        app_state.update(cx, |state, cx| {
            state.navigate(crate::state::NavSection::Settings, cx);
        });
        super::show_app(cx);
    }
}

/// A part of the panel under its label, with a few quiet words at the end of the label's line.
fn section(label: &'static str, aside: Option<&'static str>, rush: &RushTheme) -> gpui::Div {
    v_flex().w_full().px(ROW_SIDE).child(
        h_flex()
            .w_full()
            .px(INSET - ROW_SIDE)
            .pb_1()
            .items_center()
            .justify_between()
            .child(theme::section_label(label, rush))
            .children(aside.map(|aside| {
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(aside)
            })),
    )
}

fn said_at(time: String, rush: &RushTheme) -> gpui::Div {
    div()
        .flex_shrink_0()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .tabular_nums()
        .child(time)
}

/// The operator's own words, a few lines of them: they know the rest. They stand on the other
/// side, on a face of their own, so nobody has to be named.
fn asked_bubble(message: &ChatMessage, time: Option<String>, rush: &RushTheme) -> AnyElement {
    let asked = parse_operator_message(&crate::models::spaces::tags_as_text(&message.content));
    let words = asked.text.trim().to_owned();
    let files = asked.attachments.len();
    h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .items_end()
        .justify_end()
        .children(time.map(|time| said_at(time, rush).pb_2()))
        .child(
            v_flex()
                .min_w_0()
                .px_3()
                .py_1p5()
                .rounded(RADIUS_LG)
                .bg(rush.tonal)
                .when(!words.is_empty(), |said| {
                    said.child(
                        div()
                            .line_clamp(3)
                            .text_ellipsis()
                            .prose_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(words),
                    )
                })
                .when(files > 0, |said| {
                    said.child(theme::note(
                        crate::views::settings::count_noun(
                            files,
                            "file attached",
                            "files attached",
                        ),
                        rush,
                    ))
                }),
        )
        .into_any_element()
}

fn talk_on_its_way(rush: &RushTheme, cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .px(INSET)
        .gap_1()
        .children(
            [220.0, 300.0, 180.0]
                .into_iter()
                .enumerate()
                .map(|(line, width)| {
                    theme::skeleton_text(
                        ("menu-bar-talk-line", line),
                        px(width),
                        TYPE_BODY,
                        rush,
                        cx,
                    )
                }),
        )
        .into_any_element()
}

fn bot_row(
    app_state: &Entity<AppState>,
    agent: &AgentSummary,
    presence: BotPresence,
    status: String,
    rush: &RushTheme,
) -> AnyElement {
    let row = h_flex()
        .id(SharedString::from(format!("menu-bar-bot-{}", agent.id)))
        .w_full()
        .h(BOT_ROW)
        .px(INSET - ROW_SIDE)
        .gap_2()
        .items_center();
    theme::pick_row(row, false, rush)
        .on_click(opens_chat(app_state, &agent.id))
        .child(render_presence_avatar(
            SharedString::from(format!("menu-bar-bot-face-{}", agent.id)),
            Some(agent),
            &agent.id,
            BOT_SIZE,
            presence,
            Work::default(),
        ))
        .child(
            div()
                .flex_shrink_0()
                .max_w(px(150.0))
                .truncate()
                .type_size(TYPE_SECONDARY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(bot_name(agent)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .type_size(TYPE_MICRO)
                .text_color(if presence.needs_you() {
                    rush.attention
                } else {
                    rush.text_muted
                })
                .child(status),
        )
        .into_any_element()
}

fn bot_name(agent: &AgentSummary) -> String {
    crate::views::chat::roster::split_bot_name_and_role(
        &agent.name,
        agent.team_role.as_deref(),
        agent.is_main(),
    )
    .0
}

fn resting_line(
    app_state: &Entity<AppState>,
    bots: &[&AgentSummary],
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    // A place that says "+1" could as well show that one.
    let shown = if bots.len() <= RESTING_SHOWN + 1 {
        bots.len()
    } else {
        RESTING_SHOWN
    };
    let more = bots.len() - shown;
    h_flex()
        .w_full()
        .px(px(5.0))
        .items_center()
        .children(bots[..shown].iter().map(|agent| {
            let name = SharedString::from(bot_name(agent));
            let face = h_flex()
                .id(SharedString::from(format!("menu-bar-resting-{}", agent.id)))
                .size(px(BOT_SIZE + 6.0))
                .flex_shrink_0()
                .items_center()
                .justify_center();
            theme::pick_row(face, false, rush)
                .on_click(opens_chat(app_state, &agent.id))
                .tooltip(move |window, cx| {
                    Tooltip::new(format!("{name} is resting")).build(window, cx)
                })
                .child(crate::views::chat::avatar::render_bot_avatar(
                    Some(agent),
                    &agent.id,
                    BOT_SIZE,
                    cx,
                ))
        }))
        .when(more > 0, |line| {
            line.child(
                div()
                    .pl_1()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("+{more}")),
            )
        })
        .into_any_element()
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rush = *cx.rush_theme();
        if self.on_glass {
            rush = rush.on_glass();
        }
        let placeholder = placeholder(self.app_state.read(cx));
        if self.placeholder != placeholder {
            self.placeholder = placeholder.clone();
            self.composer.update(cx, |composer, cx| {
                composer.set_placeholder(placeholder, window, cx);
            });
        }
        let way_back = self.way_back(rush, cx);
        let talks = way_back.is_none();
        let talk = talks.then(|| self.talk(rush, cx)).flatten();
        // Bots do not go away with the model, but nothing is known of them without a server.
        let state = self.app_state.read(cx);
        let knows_bots = state.server_status.is_ready() && !state.server_gated();
        let menu_open = self.composer.read(cx).menu_open();
        let needs_you = knows_bots.then(|| self.needs_you(rush, cx)).flatten();
        let bots = knows_bots.then(|| self.bots(rush, cx)).flatten();
        let quota = self.quota(rush, cx);
        let view = cx.weak_entity();
        let error = self.send_error.clone();

        let content = v_flex()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .max_h(self.room.min(MAX_HEIGHT))
            .pb(SIDE)
            .gap_3()
            .child(self.header(rush, cx))
            .children(way_back)
            .children(talk)
            .when(talks, |content| {
                content.child(
                    v_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px(SIDE)
                        .gap_1p5()
                        .child(self.composer.clone())
                        .children(error.map(|error| theme::error_line(&error, &rush))),
                )
            })
            .when(
                menu_open || needs_you.is_some() || bots.is_some(),
                |content| {
                    content.child(
                        v_flex()
                            .relative()
                            .w_full()
                            .flex_shrink(1.0)
                            .min_h_0()
                            .when(menu_open, |team| team.min_h(MENU_ROOM))
                            .child(
                                v_flex()
                                    .id("menu-bar-team")
                                    .w_full()
                                    .flex_shrink(1.0)
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.team.handle)
                                    .gap_3()
                                    .children(needs_you)
                                    .children(bots),
                            )
                            .children(self.team.goes_on(self.on_glass, &rush)),
                    )
                },
            )
            .children(quota)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.measured(bounds.size.height, window, cx);
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );

        div()
            .id("menu-bar-panel")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rush.canvas)
            .text_color(rush.text)
            .font_family(crate::fonts::UI_FONT_FAMILY)
            .type_size(TYPE_BODY)
            .track_focus(&self.focus_handle)
            .on_action(|_: &Escape, _, cx| super::dismiss(cx))
            .on_action(|_: &CloseWindow, _, cx| super::dismiss(cx))
            .on_action(|_: &Quit, _, cx| {
                if !super::quit(cx) {
                    cx.quit();
                }
            })
            .on_action(|action: &NewConversation, _, cx| super::in_app(action, cx))
            .on_action(|action: &OpenSettings, _, cx| super::in_app(action, cx))
            .on_action(|action: &CheckForUpdates, _, cx| super::in_app(action, cx))
            .on_action(|action: &GoHome, _, cx| super::in_app(action, cx))
            .on_action(|action: &GoBrain, _, cx| super::in_app(action, cx))
            .on_action(|action: &GoBoard, _, cx| super::in_app(action, cx))
            .on_action(|action: &GoChannels, _, cx| super::in_app(action, cx))
            .on_action(|action: &GoSpaces, _, cx| super::in_app(action, cx))
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_turns_in_step_with_the_chat_box() {
        assert_eq!(SHEET_RADIUS, RADIUS_LG + SIDE);
    }
}
