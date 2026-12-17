//! Board page: a three-column view (To do, In progress, Needs you) of the bots' tasks, a
//! view picker (all tasks, any checked bots) and a search filter in the header row, and a live
//! task drawer.
//! The rules live in `crate::models::board`; this module only renders them.

use gpui::{
    Anchor, AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSummary, BOARD_COLUMNS, BoardDotTone, BoardFilter, BoardLoad, BoardPriority, BoardProof,
    BoardScope, BoardSidebar, BotTask, BotTaskNote, UpdateBotTaskPatch, board_agent_name,
    board_assignee, board_card_meta, board_columns, board_empty_column_text, board_expected_proof,
    board_load_state, board_open_task, board_sidebar, task_needs_you_kind,
    task_status_detail_label, task_status_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    self, ActiveRushTheme as _, DialogWidth, DotTone, ICON_MD, ICON_SM, RADIUS_LG, RADIUS_MD,
    RADIUS_PILL, RADIUS_SM, RushTheme, SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    TYPE_TITLE, TagTone, ThemeButton, field_area, field_control, ghost_button, icon_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::roster::split_bot_name_and_role;
use crate::views::composer::mention::mention_query;

/// Keep three equal lanes visible beside the sidebar. Below this minimum on narrow windows,
/// scroll horizontally to preserve readable titles and assignees.
const COLUMN_MIN_WIDTH: f32 = 172.0;
const COLUMN_GAP: f32 = 12.0;
const SEARCH_WIDTH: f32 = 220.0;
const MODAL_MAX_WIDTH: f32 = 980.0;
const MODAL_MAX_HEIGHT: f32 = 780.0;
const MODAL_DETAILS_WIDTH: f32 = 296.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ActivityFilter {
    #[default]
    All,
    Comments,
    History,
}

fn columns_min_width(padding: gpui::Pixels) -> gpui::Pixels {
    let count = BOARD_COLUMNS.len() as f32;
    px(COLUMN_MIN_WIDTH * count + COLUMN_GAP * (count - 1.0)) + padding * 2.0
}

fn matching_mention_bots<'a>(agents: &'a [AgentSummary], query: &str) -> Vec<&'a AgentSummary> {
    let q = query.trim().to_ascii_lowercase();
    agents
        .iter()
        .filter(|bot| !bot.slug.is_empty())
        .filter(|bot| {
            if q.is_empty() {
                return true;
            }
            let (short_name, _) =
                split_bot_name_and_role(&bot.name, bot.team_role.as_deref(), bot.is_main());
            bot.slug.to_ascii_lowercase().contains(&q)
                || short_name.to_ascii_lowercase().contains(&q)
        })
        .take(6)
        .collect()
}

fn replace_mention_token(text: &str, at: usize, slug: &str) -> String {
    let prefix = text.get(..at).unwrap_or("");
    format!("{prefix}@{slug} ")
}

pub struct BoardView {
    app_state: Entity<AppState>,
    search: Entity<InputState>,
    note_input: Entity<TextareaState>,
    note_task_id: Option<String>,
    reply_to_note_id: Option<String>,
    mention_selected: usize,
    activity_filter: ActivityFilter,
    filter: BoardFilter,
    /// Holds focus on the page, so Esc and Tab reach it.
    focus_handle: FocusHandle,
    /// Whether the shared task dialog is open in `gpui_component`.
    task_dialog_open: bool,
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
        let note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Add a comment… type @ to mention a bot")
                .auto_grow(2, 6)
                .submit_on_enter(true)
        });
        let search_sub = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter.search = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let note_sub = cx.subscribe_in(
            &note_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.mention_selected = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } => {
                    let text = input.read(cx).value().to_string();
                    let agents = this.app_state.read(cx).agents.clone();
                    if let Some((at, query)) = mention_query(&text, text.len()) {
                        let matches = matching_mention_bots(&agents, query);
                        if !matches.is_empty() {
                            let ix = this.mention_selected.min(matches.len() - 1);
                            let next = replace_mention_token(&text, at, &matches[ix].slug);
                            input.update(cx, |state, cx| state.set_value(next, window, cx));
                            this.mention_selected = 0;
                            cx.notify();
                            return;
                        }
                    }
                    this.submit_comment(window, cx);
                }
                _ => {}
            },
        );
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
            note_input,
            note_task_id: None,
            reply_to_note_id: None,
            mention_selected: 0,
            activity_filter: ActivityFilter::default(),
            filter: BoardFilter::default(),
            focus_handle: cx.focus_handle(),
            task_dialog_open: false,
            was_open: open,
            needs_focus: open,
            columns_scroll: gpui::ScrollHandle::new(),
            _subscriptions: vec![search_sub, note_sub, state_sub],
        }
    }

    fn sync_task_dialog(&mut self, wanted: bool, window: &mut Window, cx: &mut Context<Self>) {
        if wanted && !self.task_dialog_open {
            self.task_dialog_open = true;
            let board = cx.entity();
            cx.defer_in(window, move |_, window, cx| {
                open_task_dialog(board, window, cx);
            });
        } else if !wanted && self.task_dialog_open {
            self.task_dialog_open = false;
            cx.defer_in(window, |_, window, cx| window.close_dialog(cx));
        }
    }

    fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.reply_to_note_id = None;
        self.mention_selected = 0;
        self.app_state
            .update(cx, |s, cx| s.open_board_task(None, cx));
    }

    fn submit_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task_id) = self.app_state.read(cx).board_task_id.clone() else {
            return;
        };
        let body = self.note_input.read(cx).value().to_string();
        if body.trim().is_empty() {
            return;
        }
        let reply_to = self.reply_to_note_id.take();
        self.mention_selected = 0;
        self.note_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.app_state.update(cx, |s, cx| {
            s.post_board_comment(task_id, body, reply_to, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let searching = self.search.read(cx).focus_handle(cx).is_focused(window);
        let typing = searching || self.note_input.read(cx).focus_handle(cx).is_focused(window);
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
            "escape" if searching => {
                // Esc in search clears it and leaves it.
                // Setting the value sends no Change, so the filter is cleared here too.
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.filter.search.clear();
                window.focus(&self.focus_handle, cx);
                cx.notify();
                cx.stop_propagation();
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
                                .overflow_y_scrollbar()
                                .child(v_flex().w_full().gap_1p5().children(body)),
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
        let priority = BoardPriority::parse(&task.priority);
        let wait_badge = task
            .wait
            .as_ref()
            .and_then(|wait| match wait.state.as_str() {
                "waiting" => Some(("Waiting", rush.fill, rush.text_muted, DotTone::Stopped)),
                "overdue" => Some(("Overdue", rush.danger_surface, rush.danger, DotTone::Bad)),
                _ => None,
            })
            .or_else(|| {
                task_needs_you_kind(&task.status).map(|label| {
                    if label == "Blocked" {
                        (label, rush.danger_surface, rush.danger, DotTone::Bad)
                    } else {
                        (
                            label,
                            rush.attention_surface,
                            rush.attention,
                            DotTone::Attention,
                        )
                    }
                })
            });
        v_flex()
            .id(SharedString::from(format!("board-card-{}", task.id)))
            .w_full()
            .gap_1p5()
            .py_2p5()
            .px_2p5()
            .rounded(RADIUS_SM)
            .bg(if selected {
                rush.selection
            } else {
                rush.item_raised
            })
            .border_1()
            .border_color(if selected { rush.accent } else { rush.hair })
            .tab_index(0)
            .focus_visible(move |s| s.border_color(rush.accent))
            .cursor_pointer()
            .smooth()
            .when(!selected, |this| {
                this.hover_border(rush.border_strong)
                    .active_bg(rush.selection)
            })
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
            .when_some(wait_badge, |this, (label, bg, fg, tone)| {
                this.child(
                    h_flex().w_full().items_center().child(
                        h_flex()
                            .flex_shrink_0()
                            .h(theme::TAG_HEIGHT)
                            .px_1p5()
                            .gap_1()
                            .items_center()
                            .rounded(RADIUS_SM)
                            .bg(bg)
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(theme::status_dot(tone, &rush))
                            .child(label),
                    ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .h(px(18.0))
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .when(
                        matches!(priority, BoardPriority::Urgent | BoardPriority::High),
                        |row| {
                            let (_, prio_fg, prio_icon) = priority_style(priority, rush);
                            row.child(Icon::new(prio_icon).size(ICON_SM).text_color(prio_fg))
                        },
                    )
                    .child(div().flex_1().min_w_0().child(agent_short_label(
                        board_assignee(task),
                        agents,
                        18.0,
                        rush,
                        cx,
                    )))
                    .when(task.needs_operator_reply, |this| {
                        this.child(theme::tag("@You", TagTone::Attention, &rush))
                    })
                    .when(task.comment_count > 0, |this| {
                        this.child(
                            h_flex()
                                .flex_shrink_0()
                                .gap_1()
                                .items_center()
                                .text_color(rush.text_subtle)
                                .child(
                                    Icon::new(KitIcon::MessageSquareText)
                                        .size(ICON_SM)
                                        .text_color(rush.text_subtle),
                                )
                                .child(task.comment_count.to_string()),
                        )
                    })
                    .when_some(meta, |this, meta| {
                        this.child(div().flex_shrink_0().child(meta))
                    }),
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

    fn render_task_dialog_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let (tasks, agents, open_task) = {
            let state = self.app_state.read(cx);
            let open_task =
                board_open_task(&state.bot_tasks, state.board_task_id.as_deref()).cloned();
            (state.bot_tasks.clone(), state.agents.clone(), open_task)
        };
        let Some(task) = open_task.as_ref() else {
            return div().into_any_element();
        };
        let (
            notes,
            notes_loading,
            notes_error,
            action_busy,
            action_error,
            can_delete,
            deleting,
            delete_error,
        ) = {
            let state = self.app_state.read(cx);
            let notes: Vec<BotTaskNote> = state
                .board_task_notes
                .get(&task.id)
                .cloned()
                .unwrap_or_default();
            let notes_loading = state.board_task_notes_loading.as_deref() == Some(task.id.as_str());
            let notes_error = state
                .board_task_notes_error
                .as_ref()
                .filter(|(id, _)| id == &task.id)
                .map(|(_, err)| err.clone());
            let action_busy = state.board_task_busy.as_deref() == Some(task.id.as_str());
            let action_error = state
                .board_task_action_error
                .as_ref()
                .filter(|(id, _)| id == &task.id)
                .map(|(_, err)| err.clone());
            let can_delete = task.status == "done" && state.deleting_task.is_none();
            let deleting = state.deleting_task.as_ref() == Some(&task.id);
            let delete_error = state
                .task_delete_error
                .as_ref()
                .filter(|(id, _)| id == &task.id)
                .cloned();
            (
                notes,
                notes_loading,
                notes_error,
                action_busy,
                action_error,
                can_delete,
                deleting,
                delete_error,
            )
        };
        let priority = BoardPriority::parse(&task.priority);
        let expected_proof = board_expected_proof(task.expected_proof.as_deref());
        let linked_pr = match &expected_proof {
            BoardProof::PullRequest { url, number } => Some((url.clone(), *number)),
            _ => None,
        };
        let assignee_id = board_assignee(task);
        let assignee_short = assignee_id.map(|id| {
            let is_main = agents.iter().any(|a| a.matches_id(id) && a.is_main());
            let full = board_agent_name(id, &agents);
            split_bot_name_and_role(&full, None, is_main).0
        });

        let comment_count = notes.iter().filter(|n| !is_system_note(n)).count();
        let highlight_note_id = notes
            .iter()
            .rfind(|n| !is_system_note(n))
            .filter(|n| {
                n.author != "operator"
                    && n.author != "user"
                    && (n.mentions.iter().any(|m| m == "operator")
                        || task.status == "review"
                        || task.status == "blocked")
            })
            .map(|n| n.id.clone());

        let filtered_notes = filter_activity_notes(&notes, self.activity_filter);
        let activity_el = if notes_loading && notes.is_empty() {
            theme::loading_line("Loading activity…", &rush).into_any_element()
        } else if filtered_notes.is_empty() {
            let empty_msg = match self.activity_filter {
                ActivityFilter::All => "No comments yet. Mention @bot to wake a teammate.",
                ActivityFilter::Comments => {
                    "No comments yet. Mention @bot to discuss with teammates."
                }
                ActivityFilter::History => "No system history recorded yet.",
            };
            div()
                .px_3()
                .py_3()
                .rounded(RADIUS_MD)
                .bg(rush.item)
                .border_1()
                .border_color(rush.hair)
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child(empty_msg)
                .into_any_element()
        } else {
            render_activity_timeline(
                &filtered_notes,
                &notes,
                highlight_note_id.as_deref(),
                assignee_id,
                &agents,
                rush,
                cx,
            )
        };

        let status_callout = {
            let is_overdue = task.wait.as_ref().is_some_and(|w| w.state == "overdue");
            if task.status == "blocked" || is_overdue {
                let reason = task
                    .wait
                    .as_ref()
                    .map(|w| w.reason.trim())
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| match assignee_short.as_deref() {
                        Some(who) => {
                            format!("Blocked — comment below to guide {who}, or resume directly.")
                        }
                        None => {
                            "Blocked — assign a bot or comment below with next steps.".to_owned()
                        }
                    });
                let task_id = task.id.clone();
                let can_resume = assignee_id.is_some();
                Some(
                    h_flex()
                        .w_full()
                        .px_3p5()
                        .py_2p5()
                        .gap_2p5()
                        .items_center()
                        .rounded(RADIUS_MD)
                        .bg(rush.danger_surface)
                        .border_1()
                        .border_color(rush.danger.opacity(0.32))
                        .child(
                            Icon::new(KitIcon::CircleAlert)
                                .size(ICON_MD)
                                .text_color(rush.danger),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(reason),
                        )
                        .when(can_resume, |row| {
                            row.child(
                                theme::secondary_button("board-banner-resume")
                                    .icon(KitIcon::RotateCw)
                                    .label("Resume task")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let task_id = task_id.clone();
                                        this.app_state.update(cx, |s, cx| {
                                            s.dispatch_board_task_action(task_id, None, cx);
                                        });
                                    })),
                            )
                        })
                        .into_any_element(),
                )
            } else if task.status == "review" {
                let task_id = task.id.clone();
                Some(
                    h_flex()
                        .w_full()
                        .px_3p5()
                        .py_2p5()
                        .gap_2p5()
                        .items_center()
                        .rounded(RADIUS_MD)
                        .bg(rush.attention_surface)
                        .border_1()
                        .border_color(rush.attention.opacity(0.35))
                        .child(
                            Icon::new(KitIcon::CircleCheck)
                                .size(ICON_MD)
                                .text_color(rush.attention),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child("Waiting for your review — approve to mark done or leave feedback below."),
                        )
                        .child(
                            theme::secondary_button("board-banner-done")
                                .icon(KitIcon::Check)
                                .label("Mark done")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let task_id = task_id.clone();
                                    this.app_state.update(cx, |s, cx| {
                                        s.update_board_task(
                                            task_id,
                                            UpdateBotTaskPatch {
                                                status: Some("done".to_owned()),
                                                ..Default::default()
                                            },
                                            cx,
                                        );
                                    });
                                })),
                        )
                        .into_any_element(),
                )
            } else {
                None
            }
        };

        let proof_section = match &expected_proof {
            BoardProof::Link(url) => {
                let url_click = url.clone();
                Some(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child("Expected proof"),
                        )
                        .child(
                            div()
                                .w_full()
                                .px_3()
                                .py_2()
                                .rounded(RADIUS_SM)
                                .bg(rush.item)
                                .border_l_2()
                                .border_color(rush.success.opacity(0.45))
                                .child(
                                    div()
                                        .id("board-proof-link-main")
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.accent_text)
                                        .cursor_pointer()
                                        .hover(|s| s.underline())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.app_state
                                                .update(cx, |s, _| s.open_external_url(&url_click));
                                        }))
                                        .child(url.clone()),
                                ),
                        )
                        .into_any_element(),
                )
            }
            BoardProof::Text(text) => Some(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child("Expected proof"),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(RADIUS_SM)
                            .bg(rush.item)
                            .border_l_2()
                            .border_color(rush.success.opacity(0.45))
                            .prose_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(text.clone()),
                    )
                    .into_any_element(),
            ),
            BoardProof::None | BoardProof::PullRequest { .. } => None,
        };

        let board = cx.entity();
        let comments_filter_label = if comment_count > 0 {
            format!("Comments ({comment_count})")
        } else {
            "Comments".to_owned()
        };
        let activity_filter_control = theme::segmented_labeled(
            "board-activity-filter",
            vec![
                (ActivityFilter::All, "All".into()),
                (ActivityFilter::Comments, comments_filter_label.into()),
                (ActivityFilter::History, "History".into()),
            ],
            self.activity_filter,
            &rush,
            move |next, _, cx| {
                board.update(cx, |this, cx| {
                    this.activity_filter = next;
                    cx.notify();
                });
            },
        );

        let left_scroll = div()
            .id("board-modal-main")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_4()
                    .px_6()
                    .py_5()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                div()
                                    .type_size(TYPE_TITLE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(task.title.clone()),
                            )
                            .when_some(linked_pr, |col, (url, number)| {
                                col.child(
                                    h_flex().w_full().items_center().child(
                                        h_flex()
                                            .id("board-strip-pr")
                                            .h(theme::TAG_HEIGHT)
                                            .px_2()
                                            .gap_1()
                                            .items_center()
                                            .rounded(RADIUS_SM)
                                            .bg(rush.accent_surface)
                                            .border_1()
                                            .border_color(rush.accent.opacity(0.28))
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rush.accent_text)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.app_state.update(cx, |s, _| {
                                                    s.open_external_url(&url);
                                                });
                                            }))
                                            .child(
                                                Icon::new(KitIcon::Link)
                                                    .size(ICON_SM)
                                                    .text_color(rush.accent_text),
                                            )
                                            .child(format!("PR #{number}")),
                                    ),
                                )
                            }),
                    )
                    .when(deleting, |body| {
                        body.child(theme::loading_line("Deleting task…", &rush))
                    })
                    .when_some(delete_error, |body, (_, error)| {
                        body.child(theme::error_line(&error, &rush))
                    })
                    .when_some(status_callout, |body, callout| body.child(callout))
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child("Description"),
                            )
                            .child(if task.description.trim().is_empty() {
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child("No description")
                                    .into_any_element()
                            } else {
                                div()
                                    .prose_size(TYPE_BODY)
                                    .text_color(rush.text)
                                    .child(task.description.clone())
                                    .into_any_element()
                            }),
                    )
                    .when_some(proof_section, |body, section| body.child(section))
                    .child(
                        v_flex()
                            .gap_3()
                            .child(
                                h_flex()
                                    .w_full()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .type_size(TYPE_SECONDARY)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child("Activity"),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .type_size(TYPE_MICRO)
                                                    .text_color(rush.text_subtle)
                                                    .child("Show:"),
                                            )
                                            .child(activity_filter_control),
                                    ),
                            )
                            .when_some(notes_error, |this, err| {
                                this.child(theme::error_line(&err, &rush))
                            })
                            .child(activity_el),
                    ),
            );

        let composer_el = self.render_comment_composer(task, &notes, &agents, rush, cx);

        let left_pane = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(left_scroll)
            .child(composer_el);

        let right_sidebar = self.render_details_sidebar(
            task,
            &tasks,
            &agents,
            priority,
            action_busy,
            action_error.as_deref(),
            rush,
            cx,
        );

        let header = h_flex()
            .flex_shrink_0()
            .h(px(48.0))
            .pl_6()
            .pr_3()
            .gap_2()
            .items_center()
            .rounded_t(RADIUS_LG)
            .bg(rush.canvas)
            .border_b_1()
            .border_color(rush.hair)
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text_subtle)
            .child(
                div()
                    .size(px(20.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(RADIUS_SM)
                    .bg(rush.accent_surface)
                    .child(
                        Icon::new(KitIcon::Bookmark)
                            .size(ICON_SM)
                            .text_color(rush.accent_text),
                    ),
            )
            .child("Board")
            .child("/")
            .child(
                div()
                    .text_color(rush.text_muted)
                    .child(task_status_label(&task.status)),
            )
            .child(div().flex_1())
            .when(can_delete, |header| {
                header.child(self.delete_button(task, cx))
            })
            .child(
                icon_button("board-modal-close")
                    .tooltip("Close")
                    .on_click(|_, window, cx| window.close_dialog(cx))
                    .child(Icon::new(IconName::Close).size(ICON_MD)),
            );

        v_flex()
            .id("board-modal")
            .size_full()
            .bg(rush.canvas)
            .rounded(RADIUS_LG)
            .overflow_hidden()
            .child(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(left_pane)
                    .child(right_sidebar),
            )
            .into_any_element()
    }

    fn render_comment_composer(
        &self,
        task: &BotTask,
        notes: &[BotTaskNote],
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reply_author = self.reply_to_note_id.as_deref().and_then(|rid| {
            notes
                .iter()
                .find(|n| n.id == rid)
                .map(|n| format_note_author(&n.author, agents))
        });
        let text = self.note_input.read(cx).value().to_string();
        let mention_info = mention_query(&text, text.len()).and_then(|(at, query)| {
            let bots = matching_mention_bots(agents, query);
            (!bots.is_empty()).then_some((at, bots))
        });

        let assignee_short = board_assignee(task).map(|id| {
            let is_main = agents.iter().any(|a| a.matches_id(id) && a.is_main());
            let full = board_agent_name(id, agents);
            split_bot_name_and_role(&full, None, is_main).0
        });
        let wake_hint = match task.status.as_str() {
            "blocked" | "review" => assignee_short.as_ref().map(|name| {
                format!("Commenting wakes {name} and moves this task back to In progress.")
            }),
            _ => assignee_short
                .as_ref()
                .map(|name| format!("Commenting wakes {name}; type @ to mention another bot.")),
        };

        v_flex()
            .relative()
            .flex_shrink_0()
            .w_full()
            .gap_2()
            .px_6()
            .py_3()
            .rounded_bl(RADIUS_LG)
            .border_t_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .when_some(mention_info, |this, (at, bots)| {
                let selected_ix = self.mention_selected.min(bots.len() - 1);
                let base_text = text.clone();
                this.child(
                    div()
                        .id("board-mention-popover")
                        .occlude()
                        .absolute()
                        .left_6()
                        .right_6()
                        .bottom_full()
                        .mb_1()
                        .rounded(RADIUS_MD)
                        .bg(rush.surface)
                        .border_1()
                        .border_color(rush.hair)
                        .shadow(rush.shadow_control())
                        .p_1()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .children(bots.into_iter().enumerate().map(|(ix, bot)| {
                                    let (short, _) = split_bot_name_and_role(
                                        &bot.name,
                                        bot.team_role.as_deref(),
                                        bot.is_main(),
                                    );
                                    let next = replace_mention_token(&base_text, at, &bot.slug);
                                    let is_sel = ix == selected_ix;
                                    let slug_label = format!("@{}", bot.slug);
                                    h_flex()
                                        .id(SharedString::from(format!("board-mention-{}", bot.id)))
                                        .w_full()
                                        .px_2()
                                        .py_1()
                                        .gap_2()
                                        .items_center()
                                        .rounded(RADIUS_SM)
                                        .cursor_pointer()
                                        .bg(if is_sel {
                                            rush.selection
                                        } else {
                                            gpui::transparent_black()
                                        })
                                        .smooth()
                                        .hover_bg(rush.fill)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            let next = next.clone();
                                            view.note_input.update(cx, |input, cx| {
                                                input.set_value(next, window, cx)
                                            });
                                            view.mention_selected = 0;
                                            window.focus(
                                                &view.note_input.read(cx).focus_handle(cx),
                                                cx,
                                            );
                                            cx.notify();
                                        }))
                                        .child(render_bot_avatar(Some(bot), &bot.id, 18.0, cx))
                                        .child(
                                            div()
                                                .type_size(TYPE_SECONDARY)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rush.text)
                                                .child(short),
                                        )
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_subtle)
                                                .child(slug_label),
                                        )
                                })),
                        ),
                )
            })
            .when_some(reply_author, |this, author| {
                this.child(
                    h_flex()
                        .w_full()
                        .px_2p5()
                        .py_1()
                        .gap_2()
                        .items_center()
                        .rounded(RADIUS_SM)
                        .bg(rush.item)
                        .border_l_2()
                        .border_color(rush.accent)
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(
                            Icon::new(KitIcon::Redo2)
                                .size(ICON_SM)
                                .text_color(rush.accent_text),
                        )
                        .child(div().flex_1().child(format!("Replying to {author}")))
                        .child(ghost_button("board-cancel-reply").label("Clear").on_click(
                            cx.listener(|view, _, _, cx| {
                                view.reply_to_note_id = None;
                                cx.notify();
                            }),
                        )),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .mt_1()
                            .size(px(24.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(RADIUS_PILL)
                            .bg(rush.accent_surface)
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.accent_text)
                            .child("Y"),
                    )
                    .child(div().flex_1().min_w_0().child(field_area(&self.note_input))),
            )
            .child(
                h_flex()
                    .w_full()
                    .pl(px(32.0))
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .when_some(wake_hint, |this, hint| this.child(hint)),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_1p5()
                            .items_center()
                            .child(
                                ghost_button("board-insert-mention")
                                    .label("@")
                                    .tooltip("Mention a bot")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.note_input.update(cx, |input, cx| {
                                            let cur = input.value().to_string();
                                            let next = if cur.is_empty() || cur.ends_with(' ') {
                                                format!("{cur}@")
                                            } else {
                                                format!("{cur} @")
                                            };
                                            input.set_value(next, window, cx);
                                        });
                                        view.mention_selected = 0;
                                        window
                                            .focus(&view.note_input.read(cx).focus_handle(cx), cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                theme::primary_button("board-post-comment")
                                    .label("Comment")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_comment(window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_details_sidebar(
        &self,
        task: &BotTask,
        tasks: &[BotTask],
        agents: &[AgentSummary],
        priority: BoardPriority,
        action_busy: bool,
        action_error: Option<&str>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let board = cx.entity();
        let current_status = task.status.clone();
        let current_assignee = board_assignee(task).map(str::to_owned);
        let current_priority = task.priority.clone();

        let (status_bg, status_fg, status_border, status_dot_tone) =
            status_colors(&current_status, rush);
        let status_picker = {
            let task_id = task.id.clone();
            let board = board.clone();
            let current = current_status.clone();
            ThemeButton::custom_smooth(
                "board-status-select",
                status_bg,
                status_bg.blend(status_fg.opacity(0.08)),
                status_bg.blend(status_fg.opacity(0.14)),
                status_fg,
            )
            .compact()
            .w_full()
            .h(theme::ACTION_HEIGHT)
            .px_3()
            .rounded(RADIUS_SM)
            .border_1()
            .border_color(status_border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(theme::status_dot(status_dot_tone, &rush))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(status_fg)
                                    .child(task_status_detail_label(&current_status)),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(ICON_SM)
                            .text_color(status_fg),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = menu.min_w(px(230.0));
                for (value, label) in [
                    ("backlog", "To do"),
                    ("in_progress", "In progress"),
                    ("review", "Waiting for review"),
                    ("blocked", "Blocked"),
                    ("done", "Done"),
                ] {
                    let board = board.clone();
                    let task_id = task_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(current == value)
                            .on_click(move |_, _, cx| {
                                let task_id = task_id.clone();
                                board.update(cx, |this, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.update_board_task(
                                            task_id,
                                            UpdateBotTaskPatch {
                                                status: Some(value.to_owned()),
                                                ..Default::default()
                                            },
                                            cx,
                                        );
                                    });
                                });
                            }),
                    );
                }
                menu
            })
        };

        let assignee_display = current_assignee
            .as_deref()
            .map(|id| {
                let is_main = agents.iter().any(|a| a.matches_id(id) && a.is_main());
                let full = board_agent_name(id, agents);
                split_bot_name_and_role(&full, None, is_main).0
            })
            .unwrap_or_else(|| "Unassigned".to_owned());

        let assignee_picker = {
            let task_id = task.id.clone();
            let board = board.clone();
            let current = current_assignee.clone();
            let agent_items: Vec<(String, String)> = agents
                .iter()
                .map(|a| {
                    let short =
                        split_bot_name_and_role(&a.name, a.team_role.as_deref(), a.is_main()).0;
                    (a.id.clone(), short)
                })
                .collect();
            ThemeButton::custom_smooth(
                "board-assignee-select",
                gpui::transparent_black(),
                rush.fill,
                rush.selection,
                rush.text,
            )
            .compact()
            .w_full()
            .h(px(32.0))
            .px_2()
            .rounded(RADIUS_SM)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(match current.as_deref() {
                        Some(id) => h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(details_icon_slot(avatar(id, agents, 20.0, cx)))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(assignee_display.clone()),
                            )
                            .into_any_element(),
                        None => h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(details_icon_slot(
                                div().size(px(20.0)).rounded(RADIUS_PILL).bg(rush.fill),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child("Unassigned"),
                            )
                            .into_any_element(),
                    })
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(ICON_SM)
                            .text_color(rush.icon),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = menu.min_w(px(210.0)).item(
                    PopupMenuItem::new("Unassigned")
                        .checked(current.is_none())
                        .on_click({
                            let board = board.clone();
                            let task_id = task_id.clone();
                            move |_, _, cx| {
                                let task_id = task_id.clone();
                                board.update(cx, |this, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.update_board_task(
                                            task_id,
                                            UpdateBotTaskPatch {
                                                assigned_agent: Some(String::new()),
                                                ..Default::default()
                                            },
                                            cx,
                                        );
                                    });
                                });
                            }
                        }),
                );
                if !agent_items.is_empty() {
                    menu = menu.separator();
                }
                for (bot_id, short) in &agent_items {
                    let board = board.clone();
                    let task_id = task_id.clone();
                    let target_id = bot_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(short.clone())
                            .checked(current.as_deref() == Some(bot_id.as_str()))
                            .on_click(move |_, _, cx| {
                                let task_id = task_id.clone();
                                let target_id = target_id.clone();
                                board.update(cx, |this, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.update_board_task(
                                            task_id,
                                            UpdateBotTaskPatch {
                                                assigned_agent: Some(target_id),
                                                ..Default::default()
                                            },
                                            cx,
                                        );
                                    });
                                });
                            }),
                    );
                }
                menu
            })
        };

        let (_, prio_fg, prio_icon) = priority_style(priority, rush);
        let priority_picker = {
            let task_id = task.id.clone();
            let board = board.clone();
            let current = current_priority.to_ascii_lowercase();
            ThemeButton::custom_smooth(
                "board-priority-select",
                gpui::transparent_black(),
                rush.fill,
                rush.selection,
                rush.text,
            )
            .compact()
            .w_full()
            .h(px(32.0))
            .px_2()
            .rounded(RADIUS_SM)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(details_icon_slot(
                                Icon::new(prio_icon).size(ICON_MD).text_color(prio_fg),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(priority.label()),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(ICON_SM)
                            .text_color(rush.icon),
                    ),
            )
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let mut menu = menu.min_w(px(180.0));
                for (value, label) in [
                    ("urgent", "Urgent"),
                    ("high", "High"),
                    ("medium", "Medium"),
                    ("low", "Low"),
                ] {
                    let board = board.clone();
                    let task_id = task_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(current == value || (current.is_empty() && value == "medium"))
                            .on_click(move |_, _, cx| {
                                let task_id = task_id.clone();
                                board.update(cx, |this, cx| {
                                    this.app_state.update(cx, |s, cx| {
                                        s.update_board_task(
                                            task_id,
                                            UpdateBotTaskPatch {
                                                priority: Some(value.to_owned()),
                                                ..Default::default()
                                            },
                                            cx,
                                        );
                                    });
                                });
                            }),
                    );
                }
                menu
            })
        };

        let mark_done_btn = (!matches!(task.status.as_str(), "done" | "review")).then(|| {
            let id = task.id.clone();
            theme::secondary_button("board-details-mark-done")
                .icon(KitIcon::Check)
                .label("Mark done")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.app_state.update(cx, |s, cx| {
                        s.update_board_task(
                            id,
                            UpdateBotTaskPatch {
                                status: Some("done".to_owned()),
                                ..Default::default()
                            },
                            cx,
                        );
                    });
                }))
        });

        let dispatch_btn = (task.status == "backlog")
            .then_some(current_assignee.as_ref())
            .flatten()
            .map(|_| {
                let id = task.id.clone();
                theme::secondary_button("board-details-dispatch")
                    .icon(KitIcon::Play)
                    .label("Start task")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.app_state
                            .update(cx, |s, cx| s.dispatch_board_task_action(id, None, cx));
                    }))
            });

        let message_btn = current_assignee.as_ref().map(|bot_id| {
            let bot_id = bot_id.clone();
            theme::secondary_button("board-details-message")
                .icon(KitIcon::MessageSquareText)
                .label(format!("Message {assignee_display}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let bot_id = bot_id.clone();
                    this.task_dialog_open = false;
                    window.close_dialog(cx);
                    this.app_state
                        .update(cx, |s, cx| s.open_bot_chat(bot_id, cx));
                }))
        });

        let mut detail_rows = vec![
            details_kv_row("Assignee", assignee_picker.into_any_element(), rush),
            details_kv_row("Priority", priority_picker.into_any_element(), rush),
        ];
        if !task.created_by.is_empty() {
            let reporter_name = format_note_author(&task.created_by, agents);
            let reporter_icon = if task.created_by == "operator" || task.created_by == "user" {
                details_icon_slot(
                    div()
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(RADIUS_PILL)
                        .bg(rush.accent_surface)
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rush.accent_text)
                        .child("Y"),
                )
            } else {
                details_icon_slot(avatar(&task.created_by, agents, 20.0, cx))
            };
            detail_rows.push(details_kv_row(
                "Created by",
                h_flex()
                    .w_full()
                    .h(px(32.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .child(reporter_icon)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(reporter_name),
                    ),
                rush,
            ));
        }
        if let BoardProof::PullRequest { url, number } =
            board_expected_proof(task.expected_proof.as_deref())
        {
            detail_rows.push(details_kv_row(
                "Linked",
                h_flex()
                    .w_full()
                    .h(px(32.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .child(details_icon_slot(
                        Icon::new(KitIcon::Link)
                            .size(ICON_SM)
                            .text_color(rush.accent_text),
                    ))
                    .child(
                        div()
                            .id("board-modal-linked")
                            .min_w_0()
                            .truncate()
                            .rounded(RADIUS_SM)
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.accent_text)
                            .tab_index(0)
                            .focus_visible(move |s| s.shadow(focus_halo(rush)))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state.update(cx, |s, _| s.open_external_url(&url));
                            }))
                            .child(format!("PR #{number}")),
                    ),
                rush,
            ));
        }
        if let Some(wait) = &task.wait {
            let (state_label, dot_tone, state_color) = match wait.state.as_str() {
                "waiting" => ("Waiting", DotTone::Stopped, rush.text_muted),
                "overdue" => ("Overdue", DotTone::Attention, rush.attention),
                "resumed" => ("Resumed", DotTone::Ok, rush.success),
                "cancelled" => ("Cancelled", DotTone::Stopped, rush.text_muted),
                _ => ("Unknown", DotTone::Stopped, rush.text_muted),
            };
            detail_rows.push(details_kv_row(
                "Wait status",
                h_flex()
                    .w_full()
                    .h(px(32.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .child(details_icon_slot(theme::status_dot(dot_tone, &rush)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(state_color)
                            .child(state_label),
                    ),
                rush,
            ));
            if !wait.waiting_for.is_empty() {
                let name = if wait.waiting_for == "main"
                    || wait.waiting_for == "operator"
                    || agents.iter().any(|agent| agent.id == wait.waiting_for)
                {
                    let full = board_agent_name(&wait.waiting_for, agents);
                    split_bot_name_and_role(&full, None, wait.waiting_for == "main").0
                } else {
                    "Unavailable bot".to_owned()
                };
                detail_rows.push(details_kv_row(
                    "Participant",
                    h_flex()
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .items_center()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(name),
                    rush,
                ));
            }
            if let Some(id) = &wait.dependency_id {
                let title = tasks
                    .iter()
                    .find(|other| &other.id == id)
                    .map(|other| other.title.as_str())
                    .unwrap_or("Unavailable task");
                detail_rows.push(details_kv_row(
                    "Dependency",
                    h_flex()
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .items_center()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(title.to_owned()),
                    rush,
                ));
            }
            if let Some(due) = wait.due_at.as_deref().filter(|due| !due.trim().is_empty()) {
                let formatted = format_note_time(due).unwrap_or_else(|| due.to_owned());
                detail_rows.push(details_kv_row(
                    "Due",
                    h_flex()
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .items_center()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(formatted),
                    rush,
                ));
            }
            if let Some(outcome) = wait.outcome.as_deref().filter(|o| !o.trim().is_empty()) {
                detail_rows.push(details_kv_row(
                    "Outcome",
                    h_flex()
                        .w_full()
                        .min_h(px(32.0))
                        .px_2()
                        .items_center()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(outcome.to_owned()),
                    rush,
                ));
            }
        }

        let created_time = format_note_time(&task.created_at);
        let updated_time = format_note_time(&task.updated_at);
        let completed_time = task.completed_at.as_deref().and_then(format_note_time);

        div()
            .id("board-modal-details")
            .w(px(MODAL_DETAILS_WIDTH))
            .flex_shrink_0()
            .h_full()
            .rounded_br(RADIUS_LG)
            .border_l_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .p_4()
                    .child(status_picker)
                    .when(
                        mark_done_btn.is_some() || dispatch_btn.is_some() || message_btn.is_some(),
                        |this| {
                            this.child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .children(mark_done_btn)
                                    .children(dispatch_btn)
                                    .children(message_btn),
                            )
                        },
                    )
                    .when(action_busy, |this| {
                        this.child(theme::loading_line("Updating task…", &rush))
                    })
                    .when_some(action_error, |this, err| {
                        this.child(theme::error_line(err, &rush))
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .rounded(RADIUS_MD)
                            .bg(rush.canvas)
                            .border_1()
                            .border_color(rush.border)
                            .child(
                                h_flex()
                                    .w_full()
                                    .h(px(36.0))
                                    .px_3()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(rush.hair)
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child("Details"),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .gap_0p5()
                                    .children(detail_rows),
                            ),
                    )
                    .when(
                        created_time.is_some()
                            || updated_time.is_some()
                            || completed_time.is_some(),
                        |this| {
                            this.child(
                                v_flex()
                                    .w_full()
                                    .px_1()
                                    .gap_0p5()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .when_some(created_time, |col, t| {
                                        col.child(format!("Created {t}"))
                                    })
                                    .when_some(updated_time, |col, t| {
                                        col.child(format!("Updated {t}"))
                                    })
                                    .when_some(completed_time, |col, t| {
                                        col.child(format!("Completed {t}"))
                                    }),
                            )
                        },
                    ),
            )
            .into_any_element()
    }
}

fn is_system_note(note: &BotTaskNote) -> bool {
    note.kind == "system_event" || note.author == "system"
}

fn filter_activity_notes(notes: &[BotTaskNote], filter: ActivityFilter) -> Vec<&BotTaskNote> {
    notes
        .iter()
        .filter(|note| match filter {
            ActivityFilter::All => true,
            ActivityFilter::Comments => !is_system_note(note),
            ActivityFilter::History => is_system_note(note),
        })
        .collect()
}

fn status_colors(status: &str, rush: RushTheme) -> (Hsla, Hsla, Hsla, DotTone) {
    match status {
        "backlog" => (rush.fill, rush.text_muted, rush.hair2, DotTone::Idle),
        "in_progress" => (
            rush.accent_surface,
            rush.accent_text,
            rush.accent.opacity(0.32),
            DotTone::Live,
        ),
        "review" => (
            rush.attention_surface,
            rush.attention,
            rush.attention.opacity(0.35),
            DotTone::Attention,
        ),
        "blocked" => (
            rush.danger_surface,
            rush.danger,
            rush.danger.opacity(0.35),
            DotTone::Bad,
        ),
        "done" => (
            rush.success_surface,
            rush.success,
            rush.success.opacity(0.35),
            DotTone::Ok,
        ),
        _ => (rush.fill, rush.text_muted, rush.hair2, DotTone::Stopped),
    }
}

fn priority_style(priority: BoardPriority, rush: RushTheme) -> (Hsla, Hsla, KitIcon) {
    match priority {
        BoardPriority::Urgent => (rush.danger_surface, rush.danger, KitIcon::OctagonAlert),
        BoardPriority::High => (rush.attention_surface, rush.attention, KitIcon::ArrowUp),
        BoardPriority::Medium => (rush.accent_surface, rush.accent_text, KitIcon::Minus),
        BoardPriority::Low => (rush.fill, rush.text_muted, KitIcon::ArrowDown),
    }
}

fn format_note_author(author: &str, agents: &[AgentSummary]) -> String {
    match author {
        "operator" | "user" => "You".to_owned(),
        "system" => "System".to_owned(),
        other => {
            let is_main = agents.iter().any(|a| a.matches_id(other) && a.is_main());
            let full = board_agent_name(other, agents);
            split_bot_name_and_role(&full, None, is_main).0
        }
    }
}

fn format_note_time(raw: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(raw).ok().map(|date| {
        date.with_timezone(&chrono::Local)
            .format("%b %-d, %H:%M")
            .to_string()
    })
}

fn details_icon_slot(child: impl IntoElement) -> gpui::Div {
    div()
        .size(px(20.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}

fn details_kv_row(label: &'static str, value: impl IntoElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(32.0))
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text)
                .child(value),
        )
        .into_any_element()
}

fn agent_short_label(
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
    let is_main = agents.iter().any(|a| a.matches_id(id) && a.is_main());
    let full = board_agent_name(id, agents);
    let short = split_bot_name_and_role(&full, None, is_main).0;
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_center()
        .when(id != "operator", |this| {
            this.child(avatar(id, agents, size, cx))
        })
        .child(div().min_w_0().truncate().child(short))
        .into_any_element()
}

fn render_activity_timeline(
    notes: &[&BotTaskNote],
    all_notes: &[BotTaskNote],
    highlight_note_id: Option<&str>,
    assignee_id: Option<&str>,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<BoardView>,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2p5()
        .children(notes.iter().map(|note| {
            let stamp = format_note_time(&note.created_at);
            if is_system_note(note) {
                return h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .py_0p5()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(
                        div()
                            .size(px(18.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .child(
                                Icon::new(KitIcon::Clock)
                                    .size(ICON_SM)
                                    .text_color(rush.text_subtle),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .flex_wrap()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text_muted)
                                    .child("System"),
                            )
                            .child(note.body.clone())
                            .when_some(stamp, |row, stamp| {
                                row.child(
                                    div()
                                        .text_color(rush.text_subtle)
                                        .child(format!("· {stamp}")),
                                )
                            }),
                    )
                    .into_any_element();
            }

            let author = format_note_author(&note.author, agents);
            let is_human_author = note.author == "operator" || note.author == "user";
            let is_assignee_author = assignee_id.is_some_and(|aid| {
                aid == note.author
                    || agents
                        .iter()
                        .find(|a| a.id == aid)
                        .is_some_and(|a| a.matches_id(&note.author))
            });
            let highlighted = highlight_note_id == Some(note.id.as_str());
            let parent_quote = note.reply_to_note_id.as_deref().and_then(|rid| {
                all_notes.iter().find(|p| p.id == rid).map(|p| {
                    (
                        format_note_author(&p.author, agents),
                        p.body.trim().to_owned(),
                    )
                })
            });
            let note_id = note.id.clone();

            h_flex()
                .w_full()
                .gap_3()
                .items_start()
                .p_3()
                .rounded(RADIUS_MD)
                .bg(if highlighted {
                    rush.attention_surface
                } else {
                    rush.item_raised
                })
                .border_1()
                .border_color(if highlighted {
                    rush.attention.opacity(0.45)
                } else {
                    rush.hair
                })
                .child(div().pt_0p5().flex_shrink_0().child(if is_human_author {
                    div()
                        .size(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(RADIUS_PILL)
                        .bg(rush.accent_surface)
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rush.accent_text)
                        .child("Y")
                        .into_any_element()
                } else {
                    avatar(&note.author, agents, 24.0, cx)
                }))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rush.text)
                                        .child(author),
                                )
                                .when(is_assignee_author, |row| {
                                    row.child(theme::tag("Assignee", TagTone::Accent, &rush))
                                })
                                .when_some(stamp, |row, stamp| {
                                    row.child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child(stamp),
                                    )
                                })
                                .when(highlighted, |row| {
                                    let badge = if note.mentions.iter().any(|m| m == "operator") {
                                        "Mentioned you"
                                    } else {
                                        "Needs your reply"
                                    };
                                    row.child(
                                        div()
                                            .px_1p5()
                                            .h(theme::TAG_HEIGHT)
                                            .flex()
                                            .items_center()
                                            .rounded(RADIUS_SM)
                                            .bg(rush.canvas)
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rush.attention)
                                            .child(badge),
                                    )
                                })
                                .child(div().flex_1())
                                .child(
                                    ghost_button(SharedString::from(format!(
                                        "board-reply-{}",
                                        note.id
                                    )))
                                    .label("Reply")
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.reply_to_note_id = Some(note_id.clone());
                                        window
                                            .focus(&view.note_input.read(cx).focus_handle(cx), cx);
                                        cx.notify();
                                    })),
                                ),
                        )
                        .when_some(parent_quote, |this, (parent_author, parent_body)| {
                            this.child(
                                v_flex()
                                    .w_full()
                                    .pl_2()
                                    .py_0p5()
                                    .border_l_2()
                                    .border_color(rush.accent.opacity(0.55))
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rush.text_muted)
                                            .child(format!("Replying to {parent_author}")),
                                    )
                                    .when(!parent_body.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_subtle)
                                                .child(parent_body),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .prose_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(note.body.clone()),
                        )
                        .when(!note.mentions.is_empty(), |this| {
                            this.child(h_flex().w_full().flex_wrap().gap_1().pt_0p5().children(
                                note.mentions.iter().map(|mention| {
                                    if mention == "operator" {
                                        if highlighted {
                                            div()
                                                .flex_shrink_0()
                                                .h(theme::TAG_HEIGHT)
                                                .px_1p5()
                                                .flex()
                                                .items_center()
                                                .rounded(RADIUS_SM)
                                                .bg(rush.canvas)
                                                .border_1()
                                                .border_color(rush.attention.opacity(0.35))
                                                .type_size(TYPE_MICRO)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rush.attention)
                                                .child("@You")
                                        } else {
                                            theme::tag("@You", TagTone::Attention, &rush)
                                        }
                                    } else {
                                        let short = format_note_author(mention, agents);
                                        theme::tag(format!("@{short}"), TagTone::Accent, &rush)
                                    }
                                }),
                            ))
                        }),
                )
                .into_any_element()
        }))
        .into_any_element()
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let padding = crate::theme::page_content_padding(window);
        let state = self.app_state.read(cx);
        let active_board = state.active_section == NavSection::Board;
        let tasks = state.bot_tasks.clone();
        let agents = state.agents.clone();
        let load = board_load_state(state.work_loaded, state.work_error.as_deref());
        let open_task = board_open_task(&tasks, state.board_task_id.as_deref()).cloned();

        if std::mem::take(&mut self.needs_focus) {
            window.focus(&self.focus_handle, cx);
        }
        let open_id = open_task.as_ref().map(|t| t.id.clone());
        if open_id != self.note_task_id {
            self.note_task_id = open_id.clone();
            self.reply_to_note_id = None;
            self.mention_selected = 0;
            self.activity_filter = ActivityFilter::All;
            self.note_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.sync_task_dialog(open_task.is_some() && active_board, window, cx);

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

fn open_task_dialog(board: Entity<BoardView>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let size = window.viewport_size();
        let w = (f32::from(size.width) - 64.0).clamp(640.0, MODAL_MAX_WIDTH);
        let h = (f32::from(size.height) - 96.0).clamp(440.0, MODAL_MAX_HEIGHT);
        let closed = board.clone();
        let body = board.update(cx, |this, cx| this.render_task_dialog_body(cx));
        theme::dialog_frame(dialog, DialogWidth::Viewer(px(w)), cx)
            .p_0()
            .close_button(false)
            .overlay_closable(true)
            .on_close(move |_, _, cx| {
                closed.update(cx, |this, cx| {
                    this.task_dialog_open = false;
                    this.close_modal(cx);
                });
            })
            .child(
                div()
                    .w_full()
                    .h(px(h))
                    .rounded(RADIUS_LG)
                    .overflow_hidden()
                    .child(body),
            )
    });
}

/// The soft accent keyboard-focus halo.
#[allow(clippy::disallowed_methods)] // Soft accent focus halo exception.
fn focus_halo(rush: RushTheme) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.0), px(0.0), rush.accent.opacity(0.14)).spread_radius(px(4.0))]
}

fn avatar(id: &str, agents: &[AgentSummary], size: f32, cx: &App) -> AnyElement {
    render_bot_avatar(agents.iter().find(|a| a.id == id), id, size, cx)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(id: &str, slug: &str, name: &str) -> AgentSummary {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "slug": slug,
            "name": name,
        }))
        .expect("agent json")
    }

    #[test]
    fn matching_mention_bots_filters_by_slug_and_short_name() {
        let agents = vec![
            bot("1", "mica", "Mica · Product Designer"),
            bot("2", "ethan", "Ethan · Engineering Lead"),
            bot("3", "zulius", "Zulius"),
        ];
        assert_eq!(matching_mention_bots(&agents, "").len(), 3);
        let mica = matching_mention_bots(&agents, "mi");
        assert_eq!(mica.len(), 1);
        assert_eq!(mica[0].slug, "mica");
        let ethan = matching_mention_bots(&agents, "ETH");
        assert_eq!(ethan.len(), 1);
        assert_eq!(ethan[0].slug, "ethan");
    }

    #[test]
    fn replace_mention_token_replaces_trailing_query_with_canonical_slug() {
        assert_eq!(
            replace_mention_token("Please check @mi", 13, "mica"),
            "Please check @mica "
        );
        assert_eq!(replace_mention_token("@", 0, "ethan"), "@ethan ");
    }

    #[test]
    fn filter_activity_notes_separates_comments_and_history() {
        let sys = BotTaskNote {
            id: "1".into(),
            author: "system".into(),
            kind: "system_event".into(),
            ..Default::default()
        };
        let comment = BotTaskNote {
            id: "2".into(),
            author: "reviewer".into(),
            kind: "comment".into(),
            ..Default::default()
        };
        let notes = vec![sys, comment];
        assert_eq!(filter_activity_notes(&notes, ActivityFilter::All).len(), 2);
        let comments = filter_activity_notes(&notes, ActivityFilter::Comments);
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].id, "2");
        let history = filter_activity_notes(&notes, ActivityFilter::History);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, "1");
    }
}
