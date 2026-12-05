//! Board page: a read-only five-column view of the bots' tasks beside a collapsible sidebar of
//! views (all tasks, any checked bots, one per Space), with a search filter and a live task drawer.
//! The rules live in `crate::models::board`; this module only renders them.

use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    spinner::Spinner,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSummary, BOARD_COLUMNS, BoardDotTone, BoardFilter, BoardLoad, BoardPriority, BoardProof,
    BoardScope, BoardSidebar, BotTask, SpaceView, board_agent_name, board_assignee,
    board_card_meta, board_columns, board_empty_column_text, board_expected_proof,
    board_load_state, board_open_task, board_sidebar, board_status_tone, board_task_space,
    task_status_label,
};
use crate::shell::page_sidebar::{
    collapsible_page, header_icon_button, notch_width_for, sidebar_header, sidebar_toggle,
};
use crate::shell::rail::space_name_and_icon;
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, PAGE_SIDEBAR_WIDTH, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM,
    RADIUS_XS, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    field_control, ghost_button, icon_button, primary_button,
};
use crate::views::chat::avatar::render_bot_avatar;

/// Narrowest a column gets (mock `.cols`). Columns grow evenly to fill the page, and the board
/// scrolls sideways only when the window is narrower than five columns at this width.
const COLUMN_MIN_WIDTH: f32 = 248.0;
const COLUMN_GAP: f32 = 12.0;
const PAGE_PAD_X: f32 = 20.0;
const SEARCH_WIDTH: f32 = 220.0;
const DRAWER_WIDTH: f32 = 440.0;
const DRAWER_LABEL_WIDTH: f32 = 108.0;
/// The collapsed notch keeps Show sidebar and Search.
const NOTCH_BUTTONS: usize = 2;
/// From the notch's edge to the header title while the sidebar is hidden (mock `.clp-t`).
const NOTCH_TITLE_GAP: f32 = 28.0;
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
    /// Whether the sidebar was hidden at the last render, to move focus off it when it hides.
    was_collapsed: bool,
    /// Whether the Board was the open page at the last state change.
    was_open: bool,
    /// Take focus at the next render, so Tab and Esc reach the page once it opens.
    needs_focus: bool,
    /// The sidebar's list of views.
    views_scroll: gpui::ScrollHandle,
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
        let (was_collapsed, open) = {
            let state = app_state.read(cx);
            (
                state.page_sidebars.is_collapsed(NavSection::Board),
                state.active_section == NavSection::Board,
            )
        };
        Self {
            app_state,
            search,
            filter: BoardFilter::default(),
            focus_handle: cx.focus_handle(),
            focused_task: None,
            was_collapsed,
            was_open: open,
            needs_focus: open,
            views_scroll: gpui::ScrollHandle::new(),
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

    fn render_sidebar(
        &self,
        views: &BoardSidebar,
        show_counts: bool,
        rush: RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (agents, spaces) = {
            let state = self.app_state.read(cx);
            (state.agents.clone(), state.spaces.clone())
        };
        let count = |n: usize| show_counts.then_some(n);
        let all = self.view_row(
            0,
            BoardScope::All,
            Icon::new(KitIcon::Columns3)
                .size(px(16.0))
                .text_color(rush.icon)
                .into_any_element(),
            "All tasks".to_owned(),
            count(views.all),
            rush,
            cx,
        );
        let bots: Vec<AnyElement> = views
            .bots
            .iter()
            .enumerate()
            .map(|(index, (id, n))| {
                let leading = if id == "operator" {
                    div().size(px(18.0)).into_any_element()
                } else {
                    avatar(id, &agents, 18.0, cx)
                };
                self.view_row(
                    1 + index,
                    BoardScope::bot(id.clone()),
                    leading,
                    board_agent_name(id, &agents),
                    count(*n),
                    rush,
                    cx,
                )
            })
            .collect();
        let space_rows: Vec<AnyElement> = views
            .spaces
            .iter()
            .enumerate()
            .map(|(index, (id, n))| {
                let (name, icon) = space_name_and_icon(id, &spaces);
                self.view_row(
                    1 + views.bots.len() + index,
                    BoardScope::Space(id.clone()),
                    Icon::new(icon)
                        .size(px(16.0))
                        .text_color(rush.icon)
                        .into_any_element(),
                    name,
                    count(*n),
                    rush,
                    cx,
                )
            })
            .collect();

        v_flex()
            .w(px(PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(sidebar_header("board-sidebar-header", window))
            .child(
                div()
                    .id("board-views")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.views_scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .px_2()
                            .pb_3()
                            .gap_1()
                            .child(all)
                            .child(self.bots_label(rush, cx))
                            .child(v_flex().gap_px().children(bots))
                            .when(!space_rows.is_empty(), |this| {
                                this.child(group_label("Spaces", rush))
                                    .child(v_flex().gap_px().children(space_rows))
                            }),
                    )
                    .vertical_scrollbar(&self.views_scroll),
            )
            .into_any_element()
    }

    /// A sidebar view row (mock `.vr`): icon or avatar, name, count; the chosen one on
    /// `selection`. Tab reaches it and Enter or Space chooses it. A bot row checks or unchecks
    /// its bot, so several bots can show at once, and a checked bot row shows a check.
    #[allow(clippy::too_many_arguments)]
    fn view_row(
        &self,
        index: usize,
        scope: BoardScope,
        leading: AnyElement,
        label: String,
        count: Option<usize>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bot_row = match &scope {
            BoardScope::Bots(ids) if ids.len() == 1 => Some(ids[0].clone()),
            _ => None,
        };
        let selected = match &bot_row {
            Some(id) => self.filter.scope.has_bot(id),
            None => self.filter.scope == scope,
        };
        let checked = selected && bot_row.is_some();
        h_flex()
            .id(("board-view", index))
            .h(px(32.0))
            .px(px(10.0))
            .gap(px(10.0))
            .items_center()
            .rounded(RADIUS_SM)
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.accent))
            .cursor_pointer()
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .map(|this| {
                if selected {
                    this.bg(rush.selection)
                } else {
                    this.hover(|s| s.bg(rush.fill))
                }
            })
            .active(|s| s.bg(rush.selection))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter.scope = match &bot_row {
                    Some(id) => this.filter.scope.toggle_bot(id),
                    None => scope.clone(),
                };
                cx.notify();
            }))
            .child(leading)
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(count, |this, n| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(n.to_string()),
                )
            })
            .when(checked, |this| {
                this.child(
                    Icon::new(IconName::Check)
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(rush.text),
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
        let now = chrono::Local::now();
        let min_width = COLUMN_MIN_WIDTH * 5.0 + COLUMN_GAP * 4.0 + PAGE_PAD_X * 2.0;

        let column_els = BOARD_COLUMNS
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
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(agent_label(board_assignee(task), agents, 18.0, rush, cx)),
                    )
                    .when_some(meta, |this, meta| {
                        this.child(div().flex_shrink_0().child(meta))
                    }),
            )
            .into_any_element()
    }

    fn render_drawer(
        &self,
        task: &BotTask,
        agents: &[AgentSummary],
        spaces: &[SpaceView],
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
            .child(status_dot(tone, rush))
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
        if let Some(space) = board_task_space(task) {
            let (name, _) = space_name_and_icon(space, spaces);
            fields.push(drawer_field(
                "Space",
                div().min_w_0().truncate().child(name).into_any_element(),
                rush,
            ));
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
        let state = self.app_state.read(cx);
        let tasks = state.bot_tasks.clone();
        let agents = state.agents.clone();
        let spaces = state.spaces.clone();
        let load = board_load_state(state.work_loaded, state.work_error.as_deref());
        let open_task = board_open_task(&tasks, state.board_task_id.as_deref()).cloned();
        let collapsed = state.page_sidebars.is_collapsed(NavSection::Board);

        if std::mem::take(&mut self.needs_focus) {
            window.focus(&self.focus_handle, cx);
        }
        // Move focus into the board when a drawer opens, however it was opened, so Esc works.
        let open_id = open_task.as_ref().map(|t| t.id.clone());
        if open_id.is_some() && self.focused_task != open_id {
            window.focus(&self.focus_handle, cx);
        }
        self.focused_task = open_id.clone();
        // A view row that hides with the sidebar hands focus back to the page.
        if collapsed != self.was_collapsed {
            self.was_collapsed = collapsed;
            if collapsed && !self.search.read(cx).focus_handle(cx).is_focused(window) {
                window.focus(&self.focus_handle, cx);
            }
        }

        let views = board_sidebar(&tasks, &agents, &self.filter.scope);
        let title = if collapsed {
            match &self.filter.scope {
                BoardScope::All => "All tasks".to_owned(),
                BoardScope::Bots(ids) if ids.len() == 1 => board_agent_name(&ids[0], &agents),
                BoardScope::Bots(ids) => format!("{} bots", ids.len()),
                BoardScope::Space(id) => space_name_and_icon(id, &spaces).0,
            }
        } else {
            "Board".to_owned()
        };

        let body = match &load {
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
                        .child(err.clone()),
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

        let header_inset = if collapsed {
            notch_width_for(NOTCH_BUTTONS, window.is_fullscreen()) + px(NOTCH_TITLE_GAP)
        } else {
            px(PAGE_PAD_X)
        };
        let content = v_flex()
            .relative()
            .size_full()
            .child(
                window_drag(h_flex().id("board-header"))
                    .h(WINDOW_HEADER_HEIGHT)
                    .flex_shrink_0()
                    .pl(header_inset)
                    .pr(px(PAGE_PAD_X))
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(title),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .px(px(PAGE_PAD_X))
                    .pt_3()
                    .child(
                        div().w(px(SEARCH_WIDTH)).child(
                            field_control(Input::new(&self.search)).cleanable(true),
                        ),
                    ),
            )
            .child(body)
            .when_some(open_task, |this, task| {
                this.child(self.render_drawer(&task, &agents, &spaces, rush, cx))
            })
            .into_any_element();

        let notch = vec![
            sidebar_toggle("board-show-sidebar", true).into_any_element(),
            header_icon_button("board-notch-search", KitIcon::Search, "Search tasks")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |s, cx| s.focus(window, cx));
                }))
                .into_any_element(),
        ];
        // Counts wait for the first load and hide on an error: a missing count is not zero.
        let show_counts = load == BoardLoad::Ready;
        let sidebar = (!collapsed)
            .then(|| self.render_sidebar(&views, show_counts, rush, window, cx));

        div()
            .id("board")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(collapsible_page(
                "board-notch",
                collapsed,
                move || sidebar.unwrap_or_else(|| div().into_any_element()),
                notch,
                content,
                rush,
                window,
            ))
    }
}

/// A sidebar group label (mock `.vl`): 12px `textSubtle`, sitting low in its 28px band.
impl BoardView {
    /// The Bots group label; while any bot is checked it carries Clear, which unchecks them
    /// all and goes back to All tasks.
    fn bots_label(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let checked = matches!(self.filter.scope, BoardScope::Bots(_));
        h_flex()
            .h(px(28.0))
            .pt_2()
            .pl(px(10.0))
            .items_center()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child(div().flex_1().min_w_0().child("Bots"))
            .when(checked, |this| {
                this.child(
                    // 20px tall so the label row keeps its 28px height.
                    ghost_button("board-bots-clear")
                        .h(px(20.0))
                        .label("Clear")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter.scope = BoardScope::All;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}

fn group_label(text: &'static str, rush: RushTheme) -> AnyElement {
    div()
        .h(px(28.0))
        .pt_2()
        .px(px(10.0))
        .flex()
        .items_center()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(text)
        .into_any_element()
}

/// The chosen card's 1.5px `accent` ring; keyboard focus adds a soft blue halo.
#[allow(clippy::disallowed_methods)] // Selection ring & soft blue focus halo exception.
fn card_ring(rush: RushTheme, halo: bool) -> Vec<BoxShadow> {
    let mut ring = vec![
        BoxShadow::new(px(0.0), px(0.0), rush.accent).spread_radius(px(1.5)),
    ];
    if halo {
        ring.extend(focus_halo(rush));
    }
    ring
}

/// The soft blue keyboard-focus halo.
#[allow(clippy::disallowed_methods)] // Soft blue focus halo exception.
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

/// An 8px status dot: a `textSubtle` ring for queued work, `accent` running, `successFill`
/// done, `icon` otherwise.
pub(crate) fn status_dot(tone: BoardDotTone, rush: RushTheme) -> AnyElement {
    let dot = div().flex_shrink_0().size(px(8.0)).rounded(RADIUS_PILL);
    match tone {
        BoardDotTone::Queued => dot.border(px(1.25)).border_color(rush.text_subtle),
        BoardDotTone::Running => dot.bg(rush.accent),
        BoardDotTone::Done => dot.bg(rush.success_fill),
        BoardDotTone::Idle => dot.bg(rush.icon),
    }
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
