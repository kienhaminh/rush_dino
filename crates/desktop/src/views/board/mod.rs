//! Board page: a three-column view (To do, In progress, Needs you) of the bots' tasks, a
//! view picker (all tasks, any checked bots) and a search filter in the header row, and a live
//! task drawer.
//! The rules live in `crate::models::board`; this module only renders them.

use std::time::Duration;

use gpui::{
    Anchor, AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_base::{
    Easing,
    motion::{Presence, Transition},
};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSummary, BOARD_COLUMNS, BoardDotTone, BoardFilter, BoardLoad, BoardPriority, BoardProof,
    BoardScope, BoardSidebar, BotTask, board_agent_name, board_assignee, board_card_meta,
    board_columns, board_empty_column_text, board_expected_proof, board_load_state,
    board_open_task, board_sidebar, board_status_tone, task_status_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    self, ActiveRushTheme as _, DotTone, RADIUS_PILL, RADIUS_SM, RushTheme, SmoothHoverExt as _,
    TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, field_control, ghost_button, icon_button,
};
use crate::views::chat::avatar::render_bot_avatar;

/// Keep three equal lanes visible beside the sidebar. Below this minimum on narrow windows,
/// scroll horizontally to preserve readable titles and assignees.
const COLUMN_MIN_WIDTH: f32 = 172.0;
const COLUMN_GAP: f32 = 12.0;
const SEARCH_WIDTH: f32 = 220.0;
const DRAWER_WIDTH: f32 = 440.0;
/// Extra travel past `DRAWER_WIDTH` so `shadow_float()` clears the right clip edge before unmounting.
const DRAWER_SHADOW_MARGIN: f32 = 32.0;
const DRAWER_LABEL_WIDTH: f32 = 108.0;
/// Room around cards inside a column's scroll, so a card's ring is not clipped.
const CARD_RING_ROOM: f32 = 2.0;

fn columns_min_width(padding: gpui::Pixels) -> gpui::Pixels {
    let count = BOARD_COLUMNS.len() as f32;
    px(COLUMN_MIN_WIDTH * count + COLUMN_GAP * (count - 1.0)) + padding * 2.0
}

/// Horizontal `right` offset for the Board task drawer: flush (`0px`) when open (`progress == 1.0`),
/// tucked past the right clip edge (`-(DRAWER_WIDTH + DRAWER_SHADOW_MARGIN)`) when closed (`0.0`).
fn drawer_slide_right(progress: f32) -> gpui::Pixels {
    let t = progress.clamp(0.0, 1.0);
    px(-(DRAWER_WIDTH + DRAWER_SHADOW_MARGIN) * (1.0 - t))
}

/// Snapshot of the drawer's presence transition passed to [`BoardView::render_drawer`].
struct DrawerMotion {
    progress: f32,
    interactive: bool,
}

pub struct BoardView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    filter: BoardFilter,
    /// Holds focus on the page, so Esc and Tab reach it.
    focus_handle: FocusHandle,
    /// The drawer task focus was last moved for.
    focused_task: Option<String>,
    /// Last displayed task snapshot kept while the drawer slides closed.
    drawer_task: Option<BotTask>,
    /// Whether the Board was the open page at the last state change.
    was_open: bool,
    /// Take focus at the next render, so Tab and Esc reach the page once it opens.
    needs_focus: bool,
    /// The columns' sideways scroll, shown by a scrollbar when the window is narrow.
    columns_scroll: gpui::ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl BoardView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tasks"));
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter.search = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let state_sub = cx.observe(&app_state, |this, state, cx| {
            let open = state.read(cx).active_section == NavSection::Board;
            if open && !this.was_open {
                this.needs_focus = true;
            }
            this.was_open = open;
            if open {
                cx.notify();
            }
        });
        let open = app_state.read(cx).active_section == NavSection::Board;
        Self {
            app_state,
            search,
            filter: BoardFilter::default(),
            focus_handle: cx.focus_handle(),
            focused_task: None,
            drawer_task: None,
            was_open: open,
            needs_focus: open,
            columns_scroll: gpui::ScrollHandle::new(),
            _subscriptions: vec![search_sub, state_sub],
        }
    }

    fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.app_state
            .update(cx, |s, cx| s.open_board_task(None, cx));
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.search.read(cx).focus_handle(cx).is_focused(window);
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            // Tab and Shift-Tab walk the views, the search and the cards; ↓/↑ do the same
            // outside search.
            "tab" if !modifiers.control && !modifiers.alt && !modifiers.platform => {
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }
            "down" | "up" if !typing && !modifiers.modified() => {
                if event.keystroke.key == "down" {
                    window.focus_next(cx);
                } else {
                    window.focus_prev(cx);
                }
                cx.stop_propagation();
            }
            "escape" => {
                if typing {
                    // Esc in search clears it and leaves it.
                    // Setting the value sends no Change, so the filter is cleared here too.
                    self.search.update(cx, |s, cx| s.set_value("", window, cx));
                    self.filter.search.clear();
                    window.focus(&self.focus_handle, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if self.app_state.read(cx).board_task_id.is_some() {
                    self.close_drawer(cx);
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }

    /// The view picker at the left of the header row: the current view (All tasks, one bot or
    /// a count of bots) with its avatar and a chevron. Its menu lists All tasks and each bot with
    /// its count, in the old sidebar's order; a bot item checks or unchecks that bot, so several
    /// bots can show at once. Tab reaches the button; Enter or Space opens the menu, and the
    /// arrow keys and Enter choose.
    fn view_picker(
        &self,
        views: &BoardSidebar,
        show_counts: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agents = self.app_state.read(cx).agents.clone();
        let scope = self.filter.scope.clone();
        let (leading, label) = match &scope {
            BoardScope::Bots(ids) if ids.len() == 1 => (
                avatar(&ids[0], &agents, 18.0, cx),
                board_agent_name(&ids[0], &agents),
            ),
            BoardScope::Bots(ids) => (
                Icon::new(KitIcon::Columns3)
                    .size(crate::theme::ICON_LG)
                    .text_color(rush.icon)
                    .into_any_element(),
                format!("{} bots", ids.len()),
            ),
            BoardScope::All => (
                Icon::new(KitIcon::Columns3)
                    .size(crate::theme::ICON_LG)
                    .text_color(rush.icon)
                    .into_any_element(),
                "All tasks".to_owned(),
            ),
        };
        let all = views.all;
        let bots: Vec<(String, String, usize)> = views
            .bots
            .iter()
            .map(|(id, n)| (id.clone(), board_agent_name(id, &agents), *n))
            .collect();
        let board = cx.entity();
        ghost_button("board-view-picker")
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_color(rush.text)
                    .font_weight(FontWeight::MEDIUM)
                    .child(leading)
                    .child(div().max_w(px(220.0)).truncate().child(label))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(crate::theme::ICON_SM)
                            .text_color(rush.icon),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let with_count = |label: &str, n: usize| {
                    if show_counts {
                        format!("{label} ({n})")
                    } else {
                        label.to_owned()
                    }
                };
                let mut menu = menu.min_w(px(220.0)).item(
                    PopupMenuItem::new(with_count("All tasks", all))
                        .checked(scope == BoardScope::All)
                        .on_click({
                            let board = board.clone();
                            move |_, _, cx| {
                                board.update(cx, |this, cx| {
                                    this.filter.scope = BoardScope::All;
                                    cx.notify();
                                });
                            }
                        }),
                );
                if !bots.is_empty() {
                    menu = menu.separator().label("Bots");
                }
                for (id, name, n) in &bots {
                    let board = board.clone();
                    let bot = id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(with_count(name, *n))
                            .checked(scope.has_bot(id))
                            .on_click(move |_, _, cx| {
                                board.update(cx, |this, cx| {
                                    this.filter.scope = this.filter.scope.toggle_bot(&bot);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    fn render_columns(
        &self,
        columns: [Vec<&BotTask>; BOARD_COLUMNS.len()],
        agents: &[AgentSummary],
        open_id: Option<&str>,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if columns.iter().all(Vec::is_empty) {
            let filtered = self.filter.is_active();
            let action = filtered.then(|| {
                theme::secondary_button("board-clear-filters")
                    .label("Clear filters")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.filter = BoardFilter::default();
                        this.search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.columns_scroll.set_offset(Default::default());
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            });
            let (title, detail) = if filtered {
                (
                    "No matching tasks",
                    "Try a different search or show tasks from all bots.",
                )
            } else {
                (
                    "No tasks yet",
                    "Ask a bot in chat to track a task on the board.",
                )
            };
            return theme::notice(title, detail, action, &rush)
                .p(padding)
                .into_any_element();
        }
        let now = chrono::Local::now();
        let min_width = columns_min_width(padding);

        let column_els =
            BOARD_COLUMNS
                .iter()
                .zip(columns)
                .enumerate()
                .map(|(index, (column, items))| {
                    let count = items.len();
                    let body: Vec<AnyElement> = if items.is_empty() && !self.filter.is_active() {
                        vec![
                            div()
                                .px_2()
                                .py_2()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child(board_empty_column_text(column, &self.filter))
                                .into_any_element(),
                        ]
                    } else {
                        items
                            .into_iter()
                            .map(|task| {
                                let selected = open_id == Some(task.id.as_str());
                                let meta = board_card_meta(task, &now);
                                self.render_card(task, meta, agents, selected, rush, cx)
                            })
                            .collect()
                    };
                    v_flex()
                        .flex_1()
                        .min_w(px(COLUMN_MIN_WIDTH))
                        .h_full()
                        .min_h_0()
                        .bg(rush.item)
                        .rounded(theme::RADIUS_MD)
                        .overflow_hidden()
                        .p_1p5()
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .h(px(36.0))
                                .px_2()
                                .gap_1p5()
                                .items_center()
                                .child(board_dot(column.tone, rush))
                                .child(theme::detail_heading(column.label, &rush).flex_1())
                                .child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(count.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .id(("board-column", index))
                                .flex_1()
                                .min_h_0()
                                .m(px(-CARD_RING_ROOM))
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .gap_1p5()
                                        .children(body)
                                        .p(px(CARD_RING_ROOM)),
                                ),
                        )
                });

        div()
            .id("board-columns")
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.columns_scroll)
            // Always shown, so a narrow window tells the board scrolls sideways.
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::horizontal(&self.columns_scroll)
                        .id("board-columns-scrollbar")
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
            )
            .child(
                h_flex()
                    .h_full()
                    .w_full()
                    .min_w(min_width)
                    .items_start()
                    .gap(px(COLUMN_GAP))
                    .px(padding)
                    .pt_3()
                    .pb(padding)
                    .children(column_els),
            )
            .into_any_element()
    }

    /// Reserve two lines even for short titles so metadata aligns across lanes.
    fn render_card(
        &self,
        task: &BotTask,
        meta: Option<String>,
        agents: &[AgentSummary],
        selected: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let task_id = task.id.clone();
        v_flex()
            .id(SharedString::from(format!("board-card-{}", task.id)))
            .w_full()
            .gap_1p5()
            .py_2()
            .px_2()
            .rounded(RADIUS_SM)
            .bg(rush.item_raised)
            .border_1()
            .border_color(rush.hair)
            .tab_index(0)
            .when(selected, |this| this.shadow(card_ring(rush, false)))
            .focus_visible(move |s| s.shadow(card_ring(rush, true)))
            .cursor_pointer()
            .smooth()
            .hover_border(rush.border_strong)
            .active_bg(rush.selection)
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = task_id.clone();
                this.app_state
                    .update(cx, |s, cx| s.open_board_task(Some(id), cx));
            }))
            .child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .h(theme::line_height(TYPE_SECONDARY) * 2.0)
                    .line_clamp(2)
                    .text_ellipsis()
                    .overflow_hidden()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child(task.title.clone()),
            )
            .child(
                h_flex()
                    .w_full()
                    .h(px(18.0))
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(div().flex_1().min_w_0().child(agent_label(
                        board_assignee(task),
                        agents,
                        18.0,
                        rush,
                        cx,
                    )))
                    .when_some(meta, |this, meta| {
                        this.child(div().flex_shrink_0().child(meta))
                    }),
            )
            .when_some(
                task.wait
                    .as_ref()
                    .and_then(|wait| match wait.state.as_str() {
                        "waiting" => Some("Waiting"),
                        "overdue" => Some("Overdue"),
                        _ => None,
                    }),
                |this, label| {
                    this.child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(theme::status_dot(
                                if label == "Overdue" {
                                    DotTone::Bad
                                } else {
                                    DotTone::Stopped
                                },
                                &rush,
                            ))
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(if label == "Overdue" {
                                        rush.danger
                                    } else {
                                        rush.text_muted
                                    })
                                    .child(label),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    fn delete_button(&self, task: &BotTask, cx: &App) -> impl IntoElement + use<> {
        let id = task.id.clone();
        let title = task.title.clone();
        let server = self.app_state.read(cx).server_identity();
        let app = self.app_state.clone();
        theme::action_icon("board-delete", KitIcon::Trash, "Delete task").on_click(
            move |_, window, cx| {
                let app = app.clone();
                let id = id.clone();
                let server = server.clone();
                theme::confirm_dialog(
                    theme::Confirm {
                        title: "Delete completed task?".into(),
                        body: format!(
                            "“{title}” will be deleted for everyone. This can’t be undone."
                        )
                        .into(),
                        action: "Delete task".into(),
                        destructive: true,
                    },
                    move |_, cx| {
                        app.update(cx, |state, cx| {
                            if state.server_identity() == server {
                                state.delete_completed_task(id.clone(), cx);
                            }
                        });
                    },
                    window,
                    cx,
                );
            },
        )
    }

    fn render_drawer(
        &self,
        task: &BotTask,
        tasks: &[BotTask],
        agents: &[AgentSummary],
        motion: DrawerMotion,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let progress = motion.progress.clamp(0.0, 1.0);
        let interactive = motion.interactive;
        let right_offset = drawer_slide_right(progress);
        let state = self.app_state.read(cx);
        let can_delete = task.status == "done" && state.deleting_task.is_none();
        let deleting = state.deleting_task.as_ref() == Some(&task.id);
        let delete_error = state
            .task_delete_error
            .as_ref()
            .filter(|(id, _)| id == &task.id)
            .cloned();
        let tone = board_status_tone(&task.status);
        let column = task_status_label(&task.status);
        let priority = BoardPriority::parse(&task.priority);

        let status_chip = h_flex()
            .h(px(24.0))
            .px_2p5()
            .gap_1p5()
            .items_center()
            .rounded(RADIUS_PILL)
            .type_size(TYPE_MICRO)
            .font_weight(FontWeight::MEDIUM)
            .map(|this| match tone {
                BoardDotTone::Done => this.bg(rush.success_surface).text_color(rush.success),
                BoardDotTone::Running => this.bg(rush.accent_surface).text_color(rush.accent_text),
                BoardDotTone::NeedsYou => {
                    this.bg(rush.attention_surface).text_color(rush.attention)
                }
                BoardDotTone::Queued | BoardDotTone::Idle => {
                    this.bg(rush.fill).text_color(rush.text_muted)
                }
            })
            .child(board_dot(tone, rush))
            .child(column);

        let link = |id: &'static str, url: String, label: String, cx: &mut Context<Self>| {
            div()
                .id(id)
                .min_w_0()
                .truncate()
                .rounded(RADIUS_SM)
                .tab_index(0)
                .focus_visible(move |s| s.shadow(focus_halo(rush)))
                .cursor_pointer()
                .text_color(rush.accent_text)
                .hover(|s| s.underline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app_state.update(cx, |s, _| s.open_external_url(&url));
                }))
                .child(label)
                .into_any_element()
        };

        let mut fields = vec![drawer_field(
            "Assignee",
            agent_label(board_assignee(task), agents, 20.0, rush, cx),
            rush,
        )];
        if !task.created_by.is_empty() {
            fields.push(drawer_field(
                "Created by",
                agent_label(Some(task.created_by.as_str()), agents, 20.0, rush, cx),
                rush,
            ));
        }
        fields.push(drawer_field(
            "Priority",
            h_flex()
                .gap_2()
                .items_center()
                .child(priority_bars(priority, rush.text))
                .child(priority.label())
                .into_any_element(),
            rush,
        ));
        let mut wait_fields = Vec::new();
        if let Some(wait) = &task.wait {
            let state = match wait.state.as_str() {
                "waiting" => "Waiting",
                "overdue" => "Overdue",
                "resumed" => "Resumed",
                "cancelled" => "Cancelled",
                _ => "Unknown",
            };
            wait_fields.push(drawer_field(
                "Wait status",
                div()
                    .when(state == "Overdue", |el| el.text_color(rush.danger))
                    .child(state)
                    .into_any_element(),
                rush,
            ));
            if !wait.reason.trim().is_empty() {
                wait_fields.push(drawer_field(
                    "Reason",
                    div()
                        .w_full()
                        .min_w_0()
                        .child(wait.reason.clone())
                        .into_any_element(),
                    rush,
                ));
            }
            if !wait.waiting_for.is_empty() {
                let name = if wait.waiting_for == "main"
                    || wait.waiting_for == "operator"
                    || agents.iter().any(|agent| agent.id == wait.waiting_for)
                {
                    board_agent_name(&wait.waiting_for, agents)
                } else {
                    "Unavailable bot".to_owned()
                };
                wait_fields.push(drawer_field(
                    "Participant",
                    div().w_full().min_w_0().child(name).into_any_element(),
                    rush,
                ));
            }
            if let Some(id) = &wait.dependency_id {
                let title = tasks
                    .iter()
                    .find(|other| &other.id == id)
                    .map(|other| other.title.as_str())
                    .unwrap_or("Unavailable task");
                wait_fields.push(drawer_field(
                    "Dependency",
                    div()
                        .w_full()
                        .min_w_0()
                        .child(title.to_owned())
                        .into_any_element(),
                    rush,
                ));
            }
            if let Some(due) = wait.due_at.as_deref().filter(|due| !due.trim().is_empty()) {
                let formatted = chrono::DateTime::parse_from_rfc3339(due)
                    .map(|date| {
                        date.with_timezone(&chrono::Local)
                            .format("%b %-d, %Y %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|_| due.to_owned());
                wait_fields.push(drawer_field(
                    "Due",
                    div().w_full().min_w_0().child(formatted).into_any_element(),
                    rush,
                ));
            }
            if let Some(outcome) = wait
                .outcome
                .as_deref()
                .filter(|outcome| !outcome.trim().is_empty())
            {
                wait_fields.push(drawer_field(
                    "Outcome",
                    div()
                        .w_full()
                        .min_w_0()
                        .child(outcome.to_owned())
                        .into_any_element(),
                    rush,
                ));
            }
        }
        match board_expected_proof(task.expected_proof.as_deref()) {
            BoardProof::None => {}
            BoardProof::PullRequest { url, number } => fields.push(drawer_field(
                "Linked",
                link("board-drawer-linked", url, format!("PR #{number}"), cx),
                rush,
            )),
            BoardProof::Link(url) => fields.push(drawer_field(
                "Expected proof",
                link("board-drawer-proof", url.clone(), url, cx),
                rush,
            )),
            BoardProof::Text(text) => fields.push(drawer_field(
                "Expected proof",
                div().min_w_0().child(text).into_any_element(),
                rush,
            )),
        }

        let scrim = div()
            .id("board-drawer-scrim")
            .when(interactive, |this| {
                this.occlude()
                    .on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)))
            })
            .absolute()
            .inset_0()
            .bg(cx.theme().overlay)
            .opacity(progress);

        let panel = v_flex()
            .id("board-drawer")
            .when(interactive, |this| this.occlude())
            .absolute()
            .top_0()
            .right(right_offset)
            .bottom_0()
            .w(px(DRAWER_WIDTH))
            .max_w_full()
            .bg(rush.canvas)
            .shadow(rush.shadow_float())
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(48.0))
                    .pl_5()
                    .pr_3()
                    .gap_1p5()
                    .items_center()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child("Board")
                    .child("/")
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rush.text_muted)
                            .child(column),
                    )
                    .when(can_delete, |header| {
                        header.child(self.delete_button(task, cx))
                    })
                    .child(
                        icon_button("board-drawer-close")
                            .tooltip("Close")
                            .on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)))
                            .child(Icon::new(IconName::Close).size(crate::theme::ICON_MD)),
                    ),
            )
            .child(
                div()
                    .id("board-drawer-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_4()
                            .px_5()
                            .pt_4()
                            .pb_5()
                            .child(h_flex().child(status_chip))
                            .child(
                                div()
                                    .type_size(TYPE_TITLE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(task.title.clone()),
                            )
                            .when(deleting, |body| {
                                body.child(theme::loading_line("Deleting task…", &rush))
                            })
                            .when_some(delete_error, |body, (_, error)| {
                                body.child(theme::error_line(&error, &rush))
                            })
                            .child(v_flex().gap_3().children(fields))
                            .when(!wait_fields.is_empty(), |this| {
                                this.child(v_flex().gap_3().children(wait_fields))
                            })
                            .when(!task.description.trim().is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rush.text_subtle)
                                                .child("Description"),
                                        )
                                        .child(
                                            div()
                                                .prose_size(TYPE_BODY)
                                                .text_color(rush.text)
                                                .child(task.description.clone()),
                                        ),
                                )
                            }),
                    ),
            );

        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(scrim)
            .child(panel)
            .into_any_element()
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let padding = crate::theme::page_content_padding(window);
        let state = self.app_state.read(cx);
        let tasks = state.bot_tasks.clone();
        let agents = state.agents.clone();
        let load = board_load_state(state.work_loaded, state.work_error.as_deref());
        let open_task = board_open_task(&tasks, state.board_task_id.as_deref()).cloned();

        if std::mem::take(&mut self.needs_focus) {
            window.focus(&self.focus_handle, cx);
        }
        // Move focus into the board when a drawer opens, however it was opened, so Esc works.
        let open_id = open_task.as_ref().map(|t| t.id.clone());
        if open_id.is_some() && self.focused_task != open_id {
            window.focus(&self.focus_handle, cx);
        }
        self.focused_task = open_id.clone();

        if let Some(ref task) = open_task {
            self.drawer_task = Some(task.clone());
        }
        let drawer_transition = if theme::motion_allowed(cx) {
            Transition::new(theme::MOTION_PANEL).easing(Easing::EaseOut)
        } else {
            Transition::new(Duration::ZERO)
        };
        let drawer_presence = Presence::new("board-drawer-presence", open_task.is_some())
            .transition(drawer_transition)
            .sample(window, cx);
        if open_task.is_none() && !drawer_presence.should_render() {
            self.drawer_task = None;
        }
        let drawer_el = drawer_presence
            .should_render()
            .then(|| {
                open_task
                    .as_ref()
                    .or(self.drawer_task.as_ref())
                    .map(|task| {
                        self.render_drawer(
                            task,
                            &tasks,
                            &agents,
                            DrawerMotion {
                                progress: drawer_presence.progress,
                                interactive: open_task.is_some(),
                            },
                            rush,
                            cx,
                        )
                    })
            })
            .flatten();

        let views = board_sidebar(&tasks, &agents, &self.filter.scope);

        let mut show_scroll_hint = false;
        let body = match &load {
            BoardLoad::Loading => theme::loading_line("Loading board…", &rush)
                .flex_1()
                .justify_center()
                .p(padding)
                .into_any_element(),
            BoardLoad::Error(err) => div()
                .flex_1()
                .p(padding)
                .child(theme::load_failed(
                    "board-retry",
                    "Couldn't load the board",
                    err,
                    cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |s, cx| s.refresh_work(cx));
                    }),
                    &rush,
                ))
                .into_any_element(),
            BoardLoad::Ready => {
                let columns = board_columns(&tasks, &self.filter);
                show_scroll_hint = columns.iter().any(|column| !column.is_empty())
                    && window.viewport_size().width
                        - crate::shell::app_sidebar_width(self.app_state.read(cx))
                        < columns_min_width(padding);
                self.render_columns(columns, &agents, open_id.as_deref(), padding, rush, cx)
            }
        };

        // Counts wait for the first load and hide on an error: a missing count is not zero.
        let show_counts = load == BoardLoad::Ready;
        let picker = self.view_picker(&views, show_counts, rush, cx);

        let content = v_flex()
            .relative()
            .size_full()
            .child(
                h_flex()
                    .h(WINDOW_HEADER_HEIGHT)
                    .flex_shrink_0()
                    .pl(crate::shell::row_start(
                        padding,
                        self.app_state.read(cx),
                        window,
                    ))
                    .pr(padding)
                    .gap_3()
                    .items_center()
                    .child(picker)
                    .child(window_drag(div().id("board-header")).flex_1().h_full())
                    .child(
                        div()
                            .w(px(SEARCH_WIDTH))
                            .child(field_control(Input::new(&self.search)).cleanable(true)),
                    ),
            )
            .when(show_scroll_hint, |page| {
                page.child(
                    div()
                        .px(padding)
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Scroll sideways to see all columns"),
                )
            })
            .child(body)
            .children(drawer_el)
            .into_any_element();

        div()
            .id("board")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(crate::shell::work_area(
                content,
                rush,
                self.app_state.read(cx),
                window,
            ))
    }
}

/// The chosen card's 1.5px `accent` ring; keyboard focus adds a soft accent halo.
#[allow(clippy::disallowed_methods)] // Selection ring & soft accent focus halo exception.
fn card_ring(rush: RushTheme, halo: bool) -> Vec<BoxShadow> {
    let mut ring = vec![BoxShadow::new(px(0.0), px(0.0), rush.accent).spread_radius(px(1.5))];
    if halo {
        ring.extend(focus_halo(rush));
    }
    ring
}

/// The soft accent keyboard-focus halo.
#[allow(clippy::disallowed_methods)] // Soft accent focus halo exception.
fn focus_halo(rush: RushTheme) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.0), px(0.0), rush.accent.opacity(0.14)).spread_radius(px(4.0))]
}

fn avatar(id: &str, agents: &[AgentSummary], size: f32, cx: &App) -> AnyElement {
    render_bot_avatar(agents.iter().find(|a| a.id == id), id, size, cx)
}

/// An avatar and name for an assignee or author; "Unassigned" when empty; the operator has
/// no avatar.
fn agent_label(
    id: Option<&str>,
    agents: &[AgentSummary],
    size: f32,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let Some(id) = id else {
        return div()
            .text_color(rush.text_subtle)
            .child("Unassigned")
            .into_any_element();
    };
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .when(id != "operator", |this| {
            this.child(avatar(id, agents, size, cx))
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(board_agent_name(id, agents)),
        )
        .into_any_element()
}

/// A task state as the theme's status dot: a ring for queued work, `accent` running,
/// `attention` for needs you, `successFill` done, a filled `icon` dot otherwise.
pub(crate) fn board_dot(tone: BoardDotTone, rush: RushTheme) -> AnyElement {
    crate::theme::status_dot(
        match tone {
            BoardDotTone::Queued => DotTone::Idle,
            BoardDotTone::Running => DotTone::Live,
            BoardDotTone::NeedsYou => DotTone::Attention,
            BoardDotTone::Done => DotTone::Ok,
            BoardDotTone::Idle => DotTone::Stopped,
        },
        &rush,
    )
}

/// Three signal bars; the unlit ones are the same colour, faded.
fn priority_bars(priority: BoardPriority, color: Hsla) -> AnyElement {
    let level = priority.bar_level();
    h_flex()
        .flex_shrink_0()
        .h(px(10.0))
        .items_end()
        .gap(px(2.0))
        .children(
            [(1u8, 4.0), (2, 7.0), (3, 10.0)]
                .into_iter()
                .map(|(step, height)| {
                    div()
                        .w(px(3.0))
                        .h(px(height))
                        .rounded(crate::theme::RADIUS_MARK)
                        .bg(if step <= level {
                            color
                        } else {
                            color.opacity(0.3)
                        })
                }),
        )
        .into_any_element()
}

/// Align labels with the first line of wrapped field values.
fn drawer_field(label: &'static str, value: AnyElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .type_size(TYPE_SECONDARY)
        .child(
            div()
                .flex_shrink_0()
                .w(px(DRAWER_LABEL_WIDTH))
                .text_color(rush.text_subtle)
                .child(label),
        )
        .child(div().flex_1().min_w_0().text_color(rush.text).child(value))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_slide_right_moves_from_hidden_off_edge_to_flush() {
        let closed = px(-(DRAWER_WIDTH + DRAWER_SHADOW_MARGIN));
        assert_eq!(drawer_slide_right(0.0), closed);
        assert_eq!(drawer_slide_right(1.0), px(0.0));

        let mid = drawer_slide_right(0.5);
        assert!(mid > closed && mid < px(0.0));
        assert_eq!(mid, closed * 0.5);

        // Out-of-range progress clamps cleanly to endpoints.
        assert_eq!(drawer_slide_right(-0.2), closed);
        assert_eq!(drawer_slide_right(1.4), px(0.0));
    }
}
