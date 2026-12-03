//! Board page (web `BoardPage` + `TaskDrawer`): a read-only five-column view of the bots' tasks
//! with a filter bar and a live task drawer. The rules live in `crate::models::board`; this
//! module only renders them.

use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    popover::Popover,
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    spinner::Spinner,
    tag::Tag,
    v_flex,
};

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{
    AgentSummary, BOARD_COLUMNS, BOARD_UNASSIGNED, BoardBotTrigger, BoardDotTone, BoardFilter,
    BoardLoad, BoardPriority, BoardProof, BotTask, board_agent_name, board_assignee,
    board_bot_options, board_bot_trigger, board_columns, board_empty_column_text,
    board_expected_proof, board_load_state, board_menu_step, board_open_task,
    board_priority_trigger, board_status_tone, board_visible_labels, format_task_time,
    task_status_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM,
    RushTheme, TYPE_BODY, TYPE_EYEBROW, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    ghost_button, icon_button, primary_button, secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;

/// Columns never get narrower than this; below it the board scrolls sideways.
const COLUMN_MIN_WIDTH: f32 = 220.0;
const COLUMN_GAP: f32 = 12.0;
const PAGE_PAD_X: f32 = 20.0;
const SEARCH_WIDTH: f32 = 220.0;
const MENU_WIDTH: f32 = 224.0;
const DRAWER_WIDTH: f32 = 440.0;
const DRAWER_LABEL_WIDTH: f32 = 108.0;

pub struct BoardView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    filter: BoardFilter,
    /// Holds focus while the drawer is open, so Esc reaches it.
    focus_handle: FocusHandle,
    /// The drawer task focus was last moved for.
    focused_task: Option<String>,
    /// Focus for the bot and priority filter menus, so the arrow keys reach them.
    menu_focus: [FocusHandle; 2],
    /// The option the keyboard highlights in the open filter menu.
    menu_highlight: Option<usize>,
    /// Each filter menu's option list scroll, kept on the highlighted option.
    menu_scroll: [gpui::ScrollHandle; 2],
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
        let state_sub = cx.observe(&app_state, |_, state, cx| {
            if state.read(cx).active_section == NavSection::Board {
                cx.notify();
            }
        });
        Self {
            app_state,
            search,
            filter: BoardFilter::default(),
            focus_handle: cx.focus_handle(),
            focused_task: None,
            menu_focus: [cx.focus_handle(), cx.focus_handle()],
            menu_highlight: None,
            menu_scroll: [gpui::ScrollHandle::new(), gpui::ScrollHandle::new()],
            columns_scroll: gpui::ScrollHandle::new(),
            _subscriptions: vec![search_sub, state_sub],
        }
    }

    fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.app_state
            .update(cx, |s, cx| s.open_board_task(None, cx));
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = BoardFilter::default();
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn render_filter_bar(
        &self,
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let board = cx.entity();
        let bot_options: Vec<FilterOption> = board_bot_options(agents)
            .into_iter()
            .map(FilterOption::Bot)
            .collect();
        let priority_options: Vec<FilterOption> = BoardPriority::ALL
            .into_iter()
            .map(FilterOption::Priority)
            .collect();

        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px(px(PAGE_PAD_X))
            .pt_3()
            .child(
                div().w(px(SEARCH_WIDTH)).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .text_size(TYPE_SECONDARY),
                ),
            )
            .child(filter_menu(
                "board-filter-bots",
                MenuKeys {
                    board: board.clone(),
                    focus: self.menu_focus[0].clone(),
                    scroll: self.menu_scroll[0].clone(),
                    highlight: self.menu_highlight,
                },
                bot_trigger(&self.filter.bots, agents, rush, cx),
                bot_options,
                &self.filter,
                agents,
                rush,
            ))
            .child(filter_menu(
                "board-filter-priorities",
                MenuKeys {
                    board,
                    focus: self.menu_focus[1].clone(),
                    scroll: self.menu_scroll[1].clone(),
                    highlight: self.menu_highlight,
                },
                div()
                    .child(board_priority_trigger(&self.filter.priorities))
                    .into_any_element(),
                priority_options,
                &self.filter,
                agents,
                rush,
            ))
            .when(self.filter.is_active(), |this| {
                this.child(
                    ghost_button("board-filter-reset").label("Reset").on_click(
                        cx.listener(|this, _, window, cx| this.reset_filters(window, cx)),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_columns(
        &self,
        tasks: &[BotTask],
        agents: &[AgentSummary],
        open_id: Option<&str>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = board_columns(tasks, &self.filter);
        // Five columns share the work area and scroll sideways once they reach their minimum.
        let min_width = COLUMN_MIN_WIDTH * 5.0 + COLUMN_GAP * 4.0 + PAGE_PAD_X * 2.0;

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
                                self.render_card(task, agents, selected, rush, cx)
                            })
                            .collect()
                    };
                    v_flex()
                        .flex_1()
                        .flex_basis(px(0.0))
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
                                .gap_2()
                                .items_center()
                                .child(status_dot(board_status_tone(column.status), rush))
                                .child(
                                    div()
                                        .text_size(TYPE_BODY)
                                        .line_height(px(20.0))
                                        .font_weight(FontWeight::MEDIUM)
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
                                .overflow_y_scrollbar()
                                .child(v_flex().w_full().gap_2().children(body)),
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
                    .min_w(px(min_width))
                    .items_start()
                    .gap(px(COLUMN_GAP))
                    .px(px(PAGE_PAD_X))
                    .pt_4()
                    .pb_5()
                    .children(column_els),
            )
            .into_any_element()
    }

    fn render_card(
        &self,
        task: &BotTask,
        agents: &[AgentSummary],
        selected: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let labels = board_visible_labels(&task.labels);
        let task_id = task.id.clone();
        v_flex()
            .id(gpui::SharedString::from(format!("board-card-{}", task.id)))
            .w_full()
            .gap_2()
            .p_3()
            .rounded(RADIUS_MD)
            .bg(rush.item_raised)
            // A transparent ring at rest keeps selection from shifting the layout.
            .border_1()
            .border_color(if selected {
                rush.accent
            } else {
                gpui::transparent_black()
            })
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
            .when(!task.description.is_empty(), |this| {
                this.child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text_muted)
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(task.description.clone()),
                )
            })
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(priority_badge(BoardPriority::parse(&task.priority), rush))
                    .children(labels.into_iter().map(|l| label_badge(l, rush))),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .text_size(TYPE_SECONDARY)
                    .line_height(px(18.0))
                    .text_color(rush.text_muted)
                    .child(agent_label(board_assignee(task), agents, 18.0, rush, cx)),
            )
            .into_any_element()
    }

    fn render_drawer(
        &self,
        task: &BotTask,
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tone = board_status_tone(&task.status);
        let labels = board_visible_labels(&task.labels);
        let priority = BoardPriority::parse(&task.priority);
        let local = chrono::Local;

        let status_pill = h_flex()
            .h(px(24.0))
            .px_2()
            .gap_2()
            .items_center()
            .rounded(RADIUS_SM)
            .text_size(TYPE_MICRO)
            .font_weight(FontWeight::MEDIUM)
            .map(|this| match tone {
                BoardDotTone::Done => this.bg(rush.success_surface).text_color(rush.success),
                _ => this.bg(rush.fill).text_color(rush.text_muted),
            })
            .child(status_dot(tone, rush))
            .child(task_status_label(&task.status));

        let proof = match board_expected_proof(task.expected_proof.as_deref()) {
            BoardProof::None => subtle_text("None", rush),
            BoardProof::Text(text) => div().min_w_0().child(text).into_any_element(),
            BoardProof::Link(url) => {
                let target = url.clone();
                div()
                    .id("board-drawer-proof")
                    .min_w_0()
                    .cursor_pointer()
                    .text_color(rush.accent_text)
                    .hover(|s| s.underline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state
                            .update(cx, |s, _| s.open_external_url(&target));
                    }))
                    .child(url)
                    .into_any_element()
            }
        };

        let label_value = if labels.is_empty() {
            subtle_text("None", rush)
        } else {
            h_flex()
                .flex_wrap()
                .gap_1()
                .children(labels.into_iter().map(|l| label_badge(l, rush)))
                .into_any_element()
        };

        let time = |value: Option<&str>| {
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .child(format_task_time(value, &local))
                .into_any_element()
        };

        let mut fields = vec![
            drawer_field(
                "Assignee",
                agent_label(board_assignee(task), agents, 20.0, rush, cx),
                rush,
            ),
            drawer_field(
                "Created by",
                agent_label(
                    Some(task.created_by.as_str()).filter(|s| !s.is_empty()),
                    agents,
                    20.0,
                    rush,
                    cx,
                ),
                rush,
            ),
            drawer_field(
                "Priority",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(priority_bars(priority, rush.text))
                    .child(priority.label())
                    .into_any_element(),
                rush,
            ),
            drawer_field("Expected proof", proof, rush),
            drawer_field("Labels", label_value, rush),
            drawer_field("Created", time(Some(task.created_at.as_str())), rush),
            drawer_field("Updated", time(Some(task.updated_at.as_str())), rush),
        ];
        if let Some(done) = task.completed_at.as_deref().filter(|d| !d.is_empty()) {
            fields.push(drawer_field("Completed", time(Some(done)), rush));
        }

        let description = if task.description.is_empty() {
            div()
                .text_size(TYPE_BODY)
                .line_height(px(21.0))
                .text_color(rush.text_subtle)
                .child("No description.")
        } else {
            div()
                .text_size(TYPE_BODY)
                .line_height(px(21.0))
                .text_color(rush.text)
                .child(task.description.clone())
        };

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
            .border_l_1()
            .border_color(rush.hair)
            .shadow(rush.shadow_float())
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(48.0))
                    .pl_5()
                    .pr_3()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(
                        div()
                            .flex_1()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child("Task"),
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
                            .child(h_flex().child(status_pill))
                            .child(
                                div()
                                    .text_size(TYPE_TITLE)
                                    .line_height(px(26.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(task.title.clone()),
                            )
                            .child(v_flex().w_full().gap_1().children(fields))
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(TYPE_SECONDARY)
                                            .line_height(px(18.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rush.text_subtle)
                                            .child("Description"),
                                    )
                                    .child(description),
                            ),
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
        let state = self.app_state.read(cx);
        let tasks = state.bot_tasks.clone();
        let agents = state.agents.clone();
        let load = board_load_state(state.work_loaded, state.work_error.as_deref());
        let open_task = board_open_task(&tasks, state.board_task_id.as_deref()).cloned();

        // Move focus into the board when a drawer opens, however it was opened, so Esc works.
        let open_id = open_task.as_ref().map(|t| t.id.clone());
        if open_id.is_some() && self.focused_task != open_id {
            window.focus(&self.focus_handle, cx);
        }
        self.focused_task = open_id.clone();

        let body = match load {
            BoardLoad::Loading => h_flex()
                .px(px(PAGE_PAD_X))
                .pt_4()
                .gap_2()
                .items_center()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(Spinner::new().small().color(rush.text_muted))
                .child("Loading board…")
                .into_any_element(),
            BoardLoad::Error(err) => v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .px(px(PAGE_PAD_X))
                .child(
                    div()
                        .text_size(TYPE_HEADLINE)
                        .line_height(px(22.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child("Unable to load the board"),
                )
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text_muted)
                        .child(err),
                )
                .child(
                    div()
                        .pt_2()
                        .child(primary_button("board-retry").label("Try again").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.app_state.update(cx, |s, cx| s.refresh_work(cx));
                            }),
                        )),
                )
                .into_any_element(),
            BoardLoad::Ready => self.render_columns(&tasks, &agents, open_id.as_deref(), rush, cx),
        };

        v_flex()
            .id("board")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.search.read(cx).focus_handle(cx).is_focused(window) {
                    // Esc in search clears it and leaves it.
                    // Setting the value sends no Change, so the filter is cleared here too.
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.filter.search.clear();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if this.app_state.read(cx).board_task_id.is_some() {
                    this.close_drawer(cx);
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .bg(rush.canvas)
            .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
            .child(
                window_drag(h_flex().id("board-header"))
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
                            .child("Board"),
                    ),
            )
            .child(self.render_filter_bar(&agents, rush, cx))
            .child(body)
            .when_some(open_task, |this, task| {
                this.child(self.render_drawer(&task, &agents, rush, cx))
            })
    }
}

/// One option in a filter menu.
#[derive(Clone)]
enum FilterOption {
    Bot(String),
    Priority(BoardPriority),
}

impl FilterOption {
    fn checked(&self, filter: &BoardFilter) -> bool {
        match self {
            Self::Bot(id) => filter.bots.contains(id),
            Self::Priority(p) => filter.priorities.contains(p),
        }
    }

    fn toggle(&self, filter: &mut BoardFilter) {
        match self {
            Self::Bot(id) => filter.toggle_bot(id),
            Self::Priority(p) => filter.toggle_priority(*p),
        }
    }
}

/// A filter menu's board and keyboard state: the focus it takes when open and its highlighted option.
struct MenuKeys {
    board: Entity<BoardView>,
    focus: FocusHandle,
    /// The option list's scroll: its direct children are the options, in order.
    scroll: gpui::ScrollHandle,
    highlight: Option<usize>,
}

/// A multi-select filter: a secondary trigger opening a checkbox list that stays open while
/// toggling, with "Clear" once something is chosen.
fn filter_menu(
    id: &'static str,
    keys: MenuKeys,
    trigger_label: AnyElement,
    options: Vec<FilterOption>,
    filter: &BoardFilter,
    agents: &[AgentSummary],
    rush: RushTheme,
) -> Popover {
    let active = options.iter().any(|o| o.checked(filter));
    let checked: Vec<bool> = options.iter().map(|o| o.checked(filter)).collect();
    let agents = agents.to_vec();

    let trigger = secondary_button(id).child(
        h_flex()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(trigger_label)
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(12.0))
                    .text_color(rush.icon),
            ),
    );

    let MenuKeys {
        board,
        focus,
        scroll,
        highlight,
    } = keys;
    let open_board = board.clone();
    Popover::new(gpui::SharedString::from(format!("{id}-menu")))
        .anchor(Anchor::TopLeft)
        .trigger(trigger)
        .track_focus(&focus)
        .on_open_change(move |_, _, cx| {
            open_board.update(cx, |b, cx| {
                b.menu_highlight = None;
                cx.notify();
            });
        })
        .content(move |_, _, cx| {
            let rows = options
                .iter()
                .cloned()
                .zip(checked.iter().copied())
                .enumerate()
                .map(|(index, (option, is_checked))| {
                    let label = match &option {
                        FilterOption::Bot(bot) => {
                            let bot = Some(bot.as_str()).filter(|b| *b != BOARD_UNASSIGNED);
                            agent_label(bot, &agents, 16.0, rush, cx)
                        }
                        FilterOption::Priority(p) => h_flex()
                            .gap_2()
                            .items_center()
                            .child(priority_bars(*p, rush.text))
                            .child(p.label())
                            .into_any_element(),
                    };
                    let board = board.clone();
                    h_flex()
                        .id((id, index))
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .gap_2()
                        .items_center()
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .when(highlight == Some(index), |this| this.bg(rush.fill))
                        .hover(|s| s.bg(rush.fill))
                        .active(|s| s.bg(rush.selection))
                        .on_click(move |_, _, cx| {
                            board.update(cx, |b, cx| {
                                option.toggle(&mut b.filter);
                                cx.notify();
                            });
                        })
                        .child(Checkbox::new((id, index)).checked(is_checked))
                        .child(div().flex_1().min_w_0().child(label))
                });
            let clear_board = board.clone();
            let key_board = board.clone();
            let key_options = options.clone();
            let key_scroll = scroll.clone();
            v_flex()
                .track_focus(&focus)
                // ↑/↓ move the highlight, Enter or Space toggles it; Esc reaches the popover.
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    let key = event.keystroke.key.as_str();
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    key_board.update(cx, |b, cx| match key {
                        "down" | "up" => {
                            b.menu_highlight =
                                board_menu_step(b.menu_highlight, key_options.len(), key);
                            // Keep the highlighted option in sight in a long list.
                            if let Some(index) = b.menu_highlight {
                                key_scroll.scroll_to_item(index);
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }
                        "enter" | "space" => {
                            if let Some(option) = b.menu_highlight.and_then(|i| key_options.get(i))
                            {
                                option.toggle(&mut b.filter);
                                cx.notify();
                                cx.stop_propagation();
                            }
                        }
                        _ => {}
                    });
                })
                .w(px(MENU_WIDTH))
                .gap_1()
                .child(
                    v_flex()
                        .id("board-filter-options")
                        .relative()
                        .w_full()
                        .max_h(px(256.0))
                        .gap_0p5()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .children(rows)
                        .vertical_scrollbar(&scroll),
                )
                .when(active, |this| {
                    this.child(
                        div().pt_1().border_t_1().border_color(rush.hair).child(
                            h_flex()
                                .id("board-filter-clear")
                                .h(px(28.0))
                                .w_full()
                                .justify_center()
                                .items_center()
                                .rounded(RADIUS_SM)
                                .cursor_pointer()
                                .text_size(TYPE_MICRO)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text_muted)
                                .hover(|s| s.bg(rush.fill).text_color(rush.text))
                                .active(|s| s.bg(rush.selection))
                                .on_click(move |_, _, cx| {
                                    clear_board.update(cx, |b, cx| {
                                        if id == "board-filter-bots" {
                                            b.filter.bots.clear();
                                        } else {
                                            b.filter.priorities.clear();
                                        }
                                        cx.notify();
                                    });
                                })
                                .child("Clear"),
                        ),
                    )
                })
        })
}

/// The bot filter's trigger label: "All bots", one bot, or up to three avatars and "N bots".
fn bot_trigger(
    selected: &[String],
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    match board_bot_trigger(selected) {
        BoardBotTrigger::All => div().child("All bots").into_any_element(),
        BoardBotTrigger::Unassigned => div().child("Unassigned").into_any_element(),
        BoardBotTrigger::One(id) => agent_label(Some(&id), agents, 16.0, rush, cx),
        BoardBotTrigger::Many { count, avatars } => h_flex()
            .gap_1p5()
            .items_center()
            .when(!avatars.is_empty(), |this| {
                this.child(
                    h_flex()
                        .items_center()
                        .children(avatars.iter().enumerate().map(|(i, id)| {
                            div()
                                .when(i > 0, |d| d.ml(px(-4.0)))
                                .child(avatar(id, agents, 16.0, cx))
                        })),
                )
            })
            .child(format!("{count} bots"))
            .into_any_element(),
    }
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
        return subtle_text("Unassigned", rush);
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

fn subtle_text(text: &'static str, rush: RushTheme) -> AnyElement {
    div()
        .text_color(rush.text_subtle)
        .child(text)
        .into_any_element()
}

/// An 8px status dot: `accent` running, `successFill` done, `icon` otherwise.
fn status_dot(tone: BoardDotTone, rush: RushTheme) -> AnyElement {
    let color = match tone {
        BoardDotTone::Running => rush.accent,
        BoardDotTone::Done => rush.success_fill,
        BoardDotTone::Idle => rush.icon,
    };
    div()
        .flex_shrink_0()
        .size(px(8.0))
        .rounded(RADIUS_PILL)
        .bg(color)
        .into_any_element()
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

/// Card badge sizing (DESIGN.md: 11px medium badges, `5px` corners).
fn badge(tag: Tag) -> Tag {
    tag.h(px(20.0))
        .px(px(6.0))
        .py_0()
        .gap_1()
        .rounded(RADIUS_CONTROL_SM)
        .text_size(TYPE_EYEBROW)
        .font_weight(FontWeight::MEDIUM)
}

/// Priority badge: the bars carry the level; only urgent takes a colour.
fn priority_badge(priority: BoardPriority, rush: RushTheme) -> AnyElement {
    let (bg, fg, ring) = if priority == BoardPriority::Urgent {
        (rush.danger_surface, rush.danger, rush.danger_surface)
    } else {
        (gpui::transparent_black(), rush.text_muted, rush.hair2)
    };
    badge(Tag::custom(bg, fg, ring))
        .child(priority_bars(priority, fg))
        .child(priority.label())
        .into_any_element()
}

fn label_badge(label: &str, rush: RushTheme) -> AnyElement {
    badge(Tag::custom(
        gpui::transparent_black(),
        rush.text_muted,
        rush.hair2,
    ))
    .child(label.to_owned())
    .into_any_element()
}

/// A drawer key/value row: `108px` `textSubtle` label, `text` value.
fn drawer_field(label: &'static str, value: AnyElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(28.0))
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
