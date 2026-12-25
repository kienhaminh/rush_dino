//! The panel under the menu bar icon, a board of how the work goes: the whole of it in one
//! sentence, what is stuck or waits for the operator, what every bot is on, what was just done, and
//! what is left of each subscription. Under it, one row to write to Dino.

use chrono::Utc;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, input::Escape, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::brief::{Brief, DINO, Line, Opens, bot_name, brief};
use super::model;
use super::shape::{Outline, PANEL_WIDTH, Trail, ground, sheet_origin};
use crate::app_menu::{
    CheckForUpdates, CloseWindow, GoBoard, GoBrain, GoChannels, GoHome, GoSpaces, NewConversation,
    OpenSettings, Quit,
};
use crate::client::dictation::DictationPhase;
use crate::models::AgentSummary;
use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use crate::theme::{
    self, ActiveRushTheme as _, DotTone, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    TypeScale as _,
};
use crate::views::chat::presence::{Moves, Work, render_presence_avatar};
use crate::views::chat::renderable_message_markdown;
use crate::views::chat::roster::clean_message_preview;
use crate::views::composer::{Composer, ComposerEvent, ComposerMessage};

/// The panel is never taller, however much there is to show.
const MAX_HEIGHT: Pixels = px(760.0);
/// Before the content has been laid out once.
pub(super) const FIRST_HEIGHT: Pixels = px(320.0);
/// Where words, faces and buttons start and end.
const INSET: Pixels = px(16.0);
/// What a row under the pointer and the chat box keep from the panel's edge.
const ROW_SIDE: Pixels = px(8.0);
/// The face of a line of two rows, and of a line of one.
const FACE: f32 = 28.0;
const SMALL_FACE: f32 = 20.0;
const FACE_GAP: f32 = 10.0;
const LINE_HEIGHT: Pixels = px(46.0);
const SHORT_LINE_HEIGHT: Pixels = px(30.0);
/// Lines of one kind before the last one says how many more the Board has.
const SHOWN: usize = 4;
const DONE_SHOWN: usize = 3;
/// Of Dino's last answer; the chat has the rest.
const ANSWER_LINES: usize = 3;
/// Resting bots stand in one row; the last place says how many more there are.
const RESTING_SHOWN: usize = 9;

/// A part of the panel that scrolls in its place, and shows where it goes on.
#[derive(Default)]
struct Scrolls {
    handle: ScrollHandle,
    left: Pixels,
}

impl Scrolls {
    /// Looks at how it was laid out; true when what shows that it goes on has to change. Unless it
    /// `scrolls`, it is only short of room while the panel grows.
    fn measured(&mut self, scrolls: bool) -> bool {
        let left = if scrolls {
            theme::left_below(&self.handle)
        } else {
            px(0.0)
        };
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
    /// How tall the content wants to be, up to the room there is, and how tall a sheet the window
    /// has room for: it shrinks only once the sheet has.
    height: Pixels,
    fits: Pixels,
    /// The middle of the icon, from the sheet's left edge.
    arrow: Pixels,
    open: bool,
    outline: Outline,
    /// What the glass under it has been told, on its way to the outline.
    glass: Outline,
    trail: Trail,
    board: Scrolls,
    /// Dino's last reply had not been seen when the panel opened.
    news: bool,
    /// What went wrong with the last message, until the next one.
    send_error: Option<String>,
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
            .one_row()
            .on_glass(on_glass)
        });
        let subscriptions = vec![
            cx.observe(&app_state, |_, _, cx| cx.notify()),
            cx.observe(&composer, |_, _, cx| cx.notify()),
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
        let folded = Outline::new((0.0, 0.0), FIRST_HEIGHT, PANEL_WIDTH / 2.0);
        Self {
            app_state,
            composer,
            on_glass,
            focus_handle: cx.focus_handle(),
            window: window.window_handle(),
            placeholder,
            room: MAX_HEIGHT,
            height: FIRST_HEIGHT,
            fits: FIRST_HEIGHT,
            arrow: PANEL_WIDTH / 2.0,
            open: false,
            outline: folded,
            glass: folded,
            trail: Trail::new(folded),
            board: Scrolls::default(),
            news: false,
            send_error: None,
            _subscriptions: subscriptions,
        }
    }

    /// How tall a sheet its window has room for.
    pub fn fits(&self) -> Pixels {
        self.fits
    }

    /// What the sheet looks like now.
    pub fn outline(&self) -> Outline {
        self.outline
    }

    pub(super) fn glass(&self) -> Outline {
        self.glass
    }

    /// About to show, with this much height left on the display. `news` is that Dino has replied
    /// since the operator last looked.
    pub(super) fn opens(&mut self, room: Pixels, news: bool, cx: &mut Context<Self>) {
        self.room = room;
        self.news = news;
        self.send_error = None;
        self.board.handle.set_offset(Default::default());
        cx.notify();
    }

    /// It shows now, and comes out of the icon.
    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        cx.notify();
    }

    /// The arrow points here, counted from the sheet's left edge.
    pub fn point_at(&mut self, icon: Pixels, cx: &mut Context<Self>) {
        if self.arrow != icon {
            self.arrow = icon;
            cx.notify();
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = if takes_messages(self.app_state.read(cx)) {
            self.composer.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        };
        window.focus(&handle, cx);
    }

    /// It goes back into the icon, and nothing goes on listening.
    pub(super) fn closes(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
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

    /// Works out how tall the content wants to be. It was laid out as tall as the sheet is now:
    /// `slack` is what was left over, and `bottom` where the last of it ends.
    fn measured(
        &mut self,
        (slack, bottom): (Pixels, Pixels),
        has_board: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hidden = if has_board {
            self.board.handle.max_offset().y
        } else {
            px(0.0)
        };
        let whole = (bottom - sheet_origin().y + ROW_SIDE - slack + hidden).ceil();
        let height = whole.min(self.room.min(MAX_HEIGHT));
        if self.board.measured(whole > height) || self.height != height {
            self.height = height;
            let view = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
    }

    /// The outline to draw now, on its way to where it belongs. The sheet of glass takes it along,
    /// and the window makes room for it.
    fn take_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Pixels {
        let follow = |id: &'static str, target: Pixels, window: &mut Window, cx: &mut App| {
            let target = f32::from(target);
            px(theme::follow_value(id, target, self.open, window, cx))
        };
        let height = follow("menu-bar-height", self.height, window, cx);
        let arrow = follow("menu-bar-arrow", self.arrow, window, cx);
        let open = theme::unfold_shares(self.open, window, cx);
        self.outline = Outline::new(open, height, arrow);
        self.glass = self.trail.follow(self.outline);
        super::shape(&self.glass, cx);
        if self.glass != self.outline {
            window.request_animation_frame();
        }
        let fits = if height == self.height {
            height
        } else {
            self.fits.max(self.height)
        };
        if self.fits != fits {
            self.fits = fits;
            super::fit(cx);
        }
        height
    }

    /// How things stand, in one sentence, and the ways into the app.
    fn header(&self, brief: Option<&Brief>, rush: &RushTheme, cx: &App) -> AnyElement {
        let dino = model::main_name(self.app_state.read(cx));
        let (first, rest) = brief.map_or_else(
            || ("RushDino".to_owned(), String::new()),
            |brief| brief.headline(&dino),
        );
        let app_state = self.app_state.clone();
        h_flex()
            .w_full()
            .flex_shrink_0()
            .px(INSET)
            .pt(INSET)
            .gap_2p5()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        theme::toolbar_title(div())
                            .truncate()
                            .text_color(rush.text)
                            .child(first),
                    )
                    .when(!rest.is_empty(), |lines| {
                        lines.child(theme::note(rest, rush).truncate())
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .child(
                        theme::round_icon("menu-bar-board", KitIcon::Columns3, "Board", rush)
                            .on_click(move |_, _, cx| {
                                app_state.update(cx, |state, cx| {
                                    state.navigate(NavSection::Board, cx);
                                });
                                super::show_app(cx);
                            }),
                    )
                    .child(
                        theme::round_icon(
                            "menu-bar-open-app",
                            KitIcon::AppWindow,
                            "Open RushDino",
                            rush,
                        )
                        .on_click(|_, _, cx| super::show_app(cx)),
                    ),
            )
            .into_any_element()
    }

    /// The lines of the board, the most pressing first.
    fn board(&self, brief: &Brief, rush: RushTheme, cx: &App) -> Vec<AnyElement> {
        let state = self.app_state.read(cx);
        let now = Utc::now();
        let mut parts: Vec<AnyElement> = Vec::new();
        let lines = |lines: &[Line], shown: usize, tone: Option<DotTone>| -> Vec<AnyElement> {
            let shown = shown_of(lines.len(), shown);
            let more = lines.len() - shown;
            lines[..shown]
                .iter()
                .map(|line| self.line(line, tone, &rush, cx))
                .chain((more > 0).then(|| self.more(more, &rush)))
                .collect()
        };
        if !brief.stuck.is_empty() {
            let rows = lines(&brief.stuck, SHOWN, Some(DotTone::Attention));
            parts.push(section("Stuck", &rush).children(rows).into_any_element());
        }
        if brief.needs_you() > 0 {
            let requests = state.needs_you.iter().enumerate().map(|(index, request)| {
                crate::shell::needs_you::render_row(
                    &self.app_state,
                    state,
                    request,
                    index,
                    (FACE, FACE_GAP),
                    now,
                    rush,
                    cx,
                )
            });
            let part = section("Needs You", &rush)
                .children(requests)
                .children(lines(&brief.reviews, SHOWN, None));
            parts.push(part.into_any_element());
        }
        if !brief.working.is_empty() || !brief.waiting.is_empty() {
            let part = section("In Progress", &rush)
                .children(lines(&brief.working, usize::MAX, Some(DotTone::Live)))
                .children(lines(&brief.waiting, SHOWN, Some(DotTone::Idle)));
            parts.push(part.into_any_element());
        }
        if !brief.done.is_empty() {
            let rows = lines(&brief.done, DONE_SHOWN, None);
            parts.push(section("Done", &rush).children(rows).into_any_element());
        }
        parts
    }

    /// A line opens what it is about. A dot of its tone tells work that moves from work that
    /// rests; what is stuck says why in that colour.
    fn line(&self, line: &Line, tone: Option<DotTone>, rush: &RushTheme, cx: &App) -> AnyElement {
        let state = self.app_state.read(cx);
        let stuck = tone == Some(DotTone::Attention);
        let short = line.says.is_empty();
        let size = if short { SMALL_FACE } else { FACE };
        let (key, opens) = match &line.opens {
            Opens::Task(id) => (id, self.opens_task(id.clone())),
            Opens::Chat(bot) => (bot, self.opens_chat(bot.clone())),
        };
        let agent = line
            .bot
            .as_deref()
            .and_then(|id| state.agents.iter().find(|agent| agent.matches_id(id)));
        let face = render_presence_avatar(
            SharedString::from(format!("menu-bar-face-{key}")),
            agent,
            line.bot.as_deref().unwrap_or_default(),
            size,
            line.presence,
            if line.bot.as_deref() == Some(DINO) {
                Work::main(state)
            } else {
                Work::default()
            },
            Moves::OnHover,
        );
        let row = h_flex()
            .id(SharedString::from(format!("menu-bar-line-{key}")))
            .w_full()
            .h(if short {
                SHORT_LINE_HEIGHT
            } else {
                LINE_HEIGHT
            })
            .px(INSET - ROW_SIDE)
            .gap(px(FACE_GAP))
            .items_center();
        theme::pick_row(row, false, rush)
            .on_click(opens)
            .child(
                h_flex()
                    .w(px(FACE))
                    .flex_shrink_0()
                    .justify_center()
                    .when(line.bot.is_some(), |place| place.child(face))
                    .when(line.bot.is_none(), |place| {
                        let done = if short {
                            DotTone::Ok
                        } else {
                            DotTone::Attention
                        };
                        place.child(theme::status_dot(tone.unwrap_or(done), rush))
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .when(!short, |title| title.font_weight(gpui::FontWeight::MEDIUM))
                            .text_color(rush.text)
                            .child(line.title.clone()),
                    )
                    .when(!short, |lines| {
                        lines.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1p5()
                                .type_size(TYPE_MICRO)
                                .when(!line.who.is_empty(), |says| {
                                    says.child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w(px(130.0))
                                            .truncate()
                                            .text_color(rush.text_muted)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .child(line.who.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(if stuck {
                                            rush.attention
                                        } else {
                                            rush.text_muted
                                        })
                                        .child(line.says.clone()),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .tabular_nums()
                    .text_color(rush.text_subtle)
                    .children(
                        tone.filter(|_| !stuck)
                            .map(|tone| theme::status_dot(tone, rush)),
                    )
                    .child(line.when.clone()),
            )
            .into_any_element()
    }

    /// The rest of a long list is on the Board.
    fn more(&self, more: usize, rush: &RushTheme) -> AnyElement {
        let app_state = self.app_state.clone();
        h_flex()
            .pl(INSET - ROW_SIDE + px(FACE + FACE_GAP))
            .h(SHORT_LINE_HEIGHT)
            .items_center()
            .child(
                theme::note(format!("{more} more on the Board"), rush)
                    .id("menu-bar-more")
                    .cursor_pointer()
                    .hover(|note| note.text_color(rush.text))
                    .on_click(move |_, _, cx| {
                        app_state.update(cx, |state, cx| state.navigate(NavSection::Board, cx));
                        super::show_app(cx);
                    }),
            )
            .into_any_element()
    }

    fn opens_chat(&self, bot: String) -> Click {
        let app_state = self.app_state.clone();
        Box::new(move |_, _, cx| {
            app_state.update(cx, |state, cx| state.open_bot_chat(bot.clone(), cx));
            super::show_app(cx);
        })
    }

    fn opens_task(&self, task: String) -> Click {
        let app_state = self.app_state.clone();
        Box::new(move |_, _, cx| {
            app_state.update(cx, |state, cx| {
                state.open_board_task(Some(task.clone()), cx);
            });
            super::show_app(cx);
        })
    }

    /// The start of Dino's last words.
    fn answer(&self, rush: &RushTheme, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let reply = model::answer(&state.messages, self.news, Utc::now())?;
        // Line by line, so that the points of a list do not run into each other.
        let mut words = renderable_message_markdown(reply)
            .lines()
            .filter_map(clean_message_preview)
            .take(ANSWER_LINES)
            .collect::<Vec<_>>()
            .join("\n");
        if words.is_empty() {
            words = "Sent something to look at".to_owned();
        }
        let row = h_flex()
            .id("menu-bar-answer")
            .w_full()
            .px(INSET - ROW_SIDE)
            .py_1p5()
            .gap(px(FACE_GAP))
            .items_start();
        Some(
            theme::pick_row(row, false, rush)
                .on_click(self.opens_chat(DINO.to_owned()))
                .child(h_flex().w(px(FACE)).flex_shrink_0().justify_center().child(
                    crate::views::chat::avatar::render_bot_avatar(
                        model::main_agent(state),
                        DINO,
                        SMALL_FACE,
                        cx,
                    ),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_clamp(ANSWER_LINES)
                        .text_ellipsis()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(words),
                )
                .into_any_element(),
        )
    }

    /// The bots that are free, in one row.
    fn resting(&self, brief: &Brief, rush: &RushTheme, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        // Dino alone is no team, and the row to write to it is right below.
        if brief.resting.iter().all(|bot| bot == DINO) {
            return None;
        }
        let bots: Vec<&AgentSummary> = brief
            .resting
            .iter()
            .filter_map(|id| state.agents.iter().find(|agent| agent.matches_id(id)))
            .collect();
        let shown = shown_of(bots.len(), RESTING_SHOWN);
        let more = bots.len() - shown;
        let faces = bots[..shown].iter().map(|agent| {
            let name = SharedString::from(bot_name(agent));
            let id = if agent.is_main() { DINO } else { &agent.id };
            let face = h_flex()
                .id(SharedString::from(format!("menu-bar-resting-{id}")))
                .size(px(SMALL_FACE + 6.0))
                .flex_shrink_0()
                .items_center()
                .justify_center();
            theme::pick_row(face, false, rush)
                .on_click(self.opens_chat(id.to_owned()))
                .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                .child(crate::views::chat::avatar::render_bot_avatar(
                    Some(agent),
                    id,
                    SMALL_FACE,
                    cx,
                ))
        });
        Some(
            aside("Resting", rush)
                .child(
                    h_flex()
                        // The last face ends where the times above it end.
                        .mr(px(-3.0))
                        .items_center()
                        .children(faces)
                        .when(more > 0, |row| {
                            row.child(theme::note(format!("+{more}"), rush).pl_1().pr(px(3.0)))
                        }),
                )
                .into_any_element(),
        )
    }

    /// What is left of each subscription, in one line.
    fn quota(&self, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let rings = crate::shell::quota::quota_rings(&self.app_state, rush, cx);
        (!rings.is_empty()).then(|| {
            aside("Quota", &rush)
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
    let name: String = model::main_name(state).chars().take(24).collect();
    format!("Message {}…", name.trim_end())
}

type Click = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// How many of a list to show: a last place that says "1 more" could as well show that one.
fn shown_of(all: usize, shown: usize) -> usize {
    if all <= shown.saturating_add(1) {
        all
    } else {
        shown
    }
}

/// A part of the board under its label.
fn section(label: &'static str, rush: &RushTheme) -> gpui::Div {
    v_flex().w_full().px(ROW_SIDE).child(
        h_flex()
            .px(INSET - ROW_SIDE)
            .pb_0p5()
            .child(theme::section_label(label, rush)),
    )
}

/// A quiet row under the board: its label, and what stands at its end.
fn aside(label: &'static str, rush: &RushTheme) -> gpui::Div {
    h_flex()
        .w_full()
        .flex_shrink_0()
        .px(INSET)
        .items_center()
        .justify_between()
        .child(theme::section_label(label, rush))
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rush = *cx.rush_theme();
        if self.on_glass {
            rush = rush.on_glass();
        }
        let height = self.take_shape(window, cx);
        let outline = self.outline;
        let placeholder = placeholder(self.app_state.read(cx));
        if self.placeholder != placeholder {
            self.placeholder = placeholder.clone();
            self.composer.update(cx, |composer, cx| {
                composer.set_placeholder(placeholder, window, cx);
            });
        }
        let way_back = self.way_back(rush, cx);
        // Bots do not go away with the model, but nothing is known of them without a server.
        let state = self.app_state.read(cx);
        let knows = state.server_status.is_ready() && !state.server_gated() && state.agents_loaded;
        let brief = knows.then(|| brief(state, Utc::now()));
        let board = brief
            .as_ref()
            .map(|brief| self.board(brief, rush, cx))
            .unwrap_or_default();
        let resting = brief
            .as_ref()
            .and_then(|brief| self.resting(brief, &rush, cx));
        let quota = self.quota(rush, cx);
        let talk = way_back.is_none().then(|| {
            v_flex()
                .w_full()
                .flex_shrink_0()
                .gap_1()
                .children(
                    self.answer(&rush, cx)
                        .map(|answer| div().px(ROW_SIDE).child(answer)),
                )
                .child(
                    v_flex()
                        .px(ROW_SIDE)
                        .gap_1p5()
                        .child(self.composer.clone())
                        .children(
                            self.send_error
                                .as_ref()
                                .map(|error| theme::error_line(error, &rush)),
                        ),
                )
        });
        let view = cx.weak_entity();
        let has_board = !board.is_empty();

        let content = v_flex()
            .absolute()
            .top_0()
            .left(sheet_origin().x - outline.sheet.left())
            .w(PANEL_WIDTH)
            .h(height)
            .pb(ROW_SIDE)
            .gap_3()
            .opacity(outline.content)
            .child(self.header(brief.as_ref(), &rush, cx))
            .children(way_back)
            .when(!board.is_empty(), |content| {
                content.child(
                    v_flex()
                        .relative()
                        .w_full()
                        .flex_shrink(1.0)
                        .min_h_0()
                        .child(
                            v_flex()
                                .id("menu-bar-work")
                                .w_full()
                                .flex_shrink(1.0)
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.board.handle)
                                .gap_3()
                                .children(board),
                        )
                        .children(self.board.goes_on(self.on_glass, &rush)),
                )
            })
            .when(resting.is_some() || quota.is_some(), |content| {
                content.child(
                    v_flex()
                        .w_full()
                        .flex_shrink_0()
                        .gap_1()
                        .children(resting)
                        .children(quota),
                )
            })
            .child(
                // What is left over while the sheet shrinks stands above the chat box.
                v_flex()
                    .w_full()
                    .flex_grow(1.0)
                    .flex_shrink_0()
                    .child(div().flex_1())
                    .child(div().w_full().children(talk))
                    .on_children_prepainted(move |parts, window, cx| {
                        if let [slack, talk] = parts[..] {
                            let _ = view.update(cx, |this, cx| {
                                let laid_out = (slack.size.height, talk.bottom());
                                this.measured(laid_out, has_board, window, cx);
                            });
                        }
                    }),
            );

        div()
            .id("menu-bar-panel")
            .relative()
            .size_full()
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
            // The window reaches further than the sheet: a press there is one beside the panel.
            .on_any_mouse_down(move |press, _, cx| {
                if !outline.sheet.contains(&press.position) {
                    super::dismiss(cx);
                }
            })
            .when(!self.on_glass, |panel| {
                let clear = |color: gpui::Hsla| color.opacity(outline.solid);
                panel.child(ground(
                    outline,
                    clear(rush.canvas),
                    clear(rush.float_ring()),
                    rush.shadow_float()
                        .into_iter()
                        .map(|shadow| gpui::BoxShadow {
                            color: clear(shadow.color),
                            ..shadow
                        })
                        .collect(),
                ))
            })
            .child(
                div()
                    .absolute()
                    .left(outline.sheet.left())
                    .top(outline.sheet.top())
                    .w(outline.sheet.size.width)
                    .h(outline.sheet.size.height)
                    .overflow_hidden()
                    .child(content),
            )
    }
}

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
