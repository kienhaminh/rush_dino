//! Board page: a read-only five-column view of the bots' tasks, a view picker (all tasks, any
//! checked bots) and a search filter in the header row, and a live task drawer.
//! The rules live in `crate::models::board`; this module only renders them.

use gpui::{
    Anchor, AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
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
use crate::theme::{
    self, ActiveRushTheme as _, DotTone, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_XS, RushTheme,
    TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, field_control, ghost_button, icon_button,
};
use crate::views::chat::avatar::render_bot_avatar;

/// Narrowest a column gets (mock `.cols`). Columns grow evenly to fill the page, and the board
/// scrolls sideways only when the window is narrower than five columns at this width.
const COLUMN_MIN_WIDTH: f32 = 248.0;
const COLUMN_GAP: f32 = 12.0;
const SEARCH_WIDTH: f32 = 220.0;
const DRAWER_WIDTH: f32 = 440.0;
const DRAWER_LABEL_WIDTH: f32 = 108.0;
/// Room above and below the cards inside a column's scroll, so a card's ring is not clipped.
const CARD_RING_ROOM: f32 = 2.0;

pub struct BoardView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    filter: BoardFilter,
    /// Holds focus on the page, so Esc and Tab reach it.
    focus_handle: FocusHandle,
    /// The drawer task focus was last moved for.
    focused_task: Option<String>,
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
                    .size(px(16.0))
                    .text_color(rush.icon)
                    .into_any_element(),
                format!("{} bots", ids.len()),
            ),
            BoardScope::All => (
                Icon::new(KitIcon::Columns3)
                    .size(px(16.0))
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
                            .size(px(12.0))
                            .text_color(rush.icon),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let with_count = |label: &str, n: usize| {
                    if show_counts {
                        format!("{label}  {n}")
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
        tasks: &[BotTask],
        agents: &[AgentSummary],
        open_id: Option<&str>,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = board_columns(tasks, &self.filter);
        let now = chrono::Local::now();
        let min_width = px(COLUMN_MIN_WIDTH * 5.0 + COLUMN_GAP * 4.0) + padding * 2.0;

        let column_els =
            BOARD_COLUMNS
                .iter()
                .zip(columns)
                .enumerate()
                .map(|(index, (column, items))| {
                    let count = items.len();
                    let body: Vec<AnyElement> = if items.is_empty() {
                        vec![
                            div()
                                .px_1()
                                .py_2()
                                .text_size(TYPE_SECONDARY)
                                .line_height(px(18.0))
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
                        .p_2()
                        .gap_2()
                        .rounded(RADIUS_LG)
                        .bg(rush.item)
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .h(px(28.0))
                                .px_1()
                                .gap_1p5()
                                .items_center()
                                .child(board_dot(board_status_tone(column.status), rush))
                                .child(
                                    crate::theme::section_heading(div())
                                        .text_color(rush.text)
                                        .child(column.label),
                                )
                                .child(
                                    div()
                                        .text_size(TYPE_MICRO)
                                        .line_height(px(16.0))
                                        .text_color(rush.text_subtle)
                                        .child(count.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .id(("board-column", index))
                                .flex_1()
                                .min_h_0()
                                .my(px(-CARD_RING_ROOM))
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .py(px(CARD_RING_ROOM))
                                        .gap_2()
                                        .children(body),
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
                    .pt_4()
                    .pb(padding)
                    .children(column_els),
            )
            .into_any_element()
    }

    /// A card (mock `.kc .card`): the title, then the bot and the meta slot.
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
            .gap_2()
            .p_3()
            .rounded(RADIUS_MD)
            .bg(rush.item_raised)
            .tab_index(0)
            .when(selected, |this| this.shadow(card_ring(rush, false)))
            .focus_visible(move |s| s.shadow(card_ring(rush, true)))
            .cursor_pointer()
            .hover(|s| s.bg(rush.fill))
            .active(|s| s.bg(rush.selection))
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = task_id.clone();
                this.app_state
                    .update(cx, |s, cx| s.open_board_task(Some(id), cx));
            }))
            .child(
                div()
                    .text_size(TYPE_BODY)
                    .line_height(px(21.0))
                    .text_color(rush.text)
                    .child(task.title.clone()),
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
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(if label == "Overdue" {
                                rush.danger
                            } else {
                                rush.text_muted
                            })
                            .child(label),
                    )
                },
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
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
            .into_any_element()
    }

    fn render_drawer(
        &self,
        task: &BotTask,
        tasks: &[BotTask],
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tone = board_status_tone(&task.status);
        let column = task_status_label(&task.status);
        let priority = BoardPriority::parse(&task.priority);

        let status_chip = h_flex()
            .h(px(24.0))
            .px_2p5()
            .gap_1p5()
            .items_center()
            .rounded(RADIUS_PILL)
            .text_size(TYPE_MICRO)
            .font_weight(FontWeight::MEDIUM)
            .map(|this| match tone {
                BoardDotTone::Done => this.bg(rush.success_surface).text_color(rush.success),
                BoardDotTone::Running => this.bg(rush.accent_surface).text_color(rush.accent_text),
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
                .rounded(RADIUS_XS)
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
        if let Some(wait) = &task.wait {
            let state = match wait.state.as_str() {
                "waiting" => "Waiting",
                "overdue" => "Overdue",
                "resumed" => "Resumed",
                "cancelled" => "Cancelled",
                _ => "Unknown",
            };
            fields.push(drawer_field(
                "Wait status",
                div()
                    .when(state == "Overdue", |el| el.text_color(rush.danger))
                    .child(state)
                    .into_any_element(),
                rush,
            ));
            if !wait.reason.trim().is_empty() {
                fields.push(drawer_field(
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
                fields.push(drawer_field(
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
                fields.push(drawer_field(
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
                fields.push(drawer_field(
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
                fields.push(drawer_field(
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
            .occlude()
            .absolute()
            .inset_0()
            .bg(cx.theme().overlay)
            .on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)));

        let panel = v_flex()
            .id("board-drawer")
            .occlude()
            .absolute()
            .top_0()
            .right_0()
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
                    .border_b_1()
                    .border_color(rush.hair)
                    .text_size(TYPE_SECONDARY)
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
                    .child(
                        icon_button("board-drawer-close")
                            .tooltip("Close")
                            .on_click(cx.listener(|this, _, _, cx| this.close_drawer(cx)))
                            .child(Icon::new(IconName::Close).size(px(14.0))),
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
                                    .text_size(TYPE_TITLE)
                                    .line_height(px(26.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(task.title.clone()),
                            )
                            .child(v_flex().w_full().gap_0p5().children(fields))
                            .when(!task.description.trim().is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(TYPE_MICRO)
                                                .line_height(px(16.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rush.text_subtle)
                                                .child("Description"),
                                        )
                                        .child(
                                            div()
                                                .text_size(TYPE_BODY)
                                                .line_height(px(21.0))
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

        let views = board_sidebar(&tasks, &agents, &self.filter.scope);

        let body = match &load {
            BoardLoad::Loading => theme::loading_line("Loading board…", &rush)
                .px(padding)
                .pt_4()
                .pb(padding)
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
                self.render_columns(&tasks, &agents, open_id.as_deref(), padding, rush, cx)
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
            .child(body)
            .when_some(open_task, |this, task| {
                this.child(self.render_drawer(&task, &tasks, &agents, rush, cx))
            })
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
/// `successFill` done, a filled `icon` dot otherwise.
pub(crate) fn board_dot(tone: BoardDotTone, rush: RushTheme) -> AnyElement {
    crate::theme::status_dot(
        match tone {
            BoardDotTone::Queued => DotTone::Idle,
            BoardDotTone::Running => DotTone::Live,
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
                        .rounded(px(1.0))
                        .bg(if step <= level {
                            color
                        } else {
                            color.opacity(0.3)
                        })
                }),
        )
        .into_any_element()
}

/// A drawer key/value row (mock `.kvs`): `108px` `textSubtle` label, `text` value.
fn drawer_field(label: &'static str, value: AnyElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(30.0))
        .items_center()
        .text_size(TYPE_SECONDARY)
        .child(
            div()
                .flex_shrink_0()
                .w(px(DRAWER_LABEL_WIDTH))
                .text_color(rush.text_subtle)
                .child(label),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .text_color(rush.text)
                .child(value),
        )
        .into_any_element()
}
