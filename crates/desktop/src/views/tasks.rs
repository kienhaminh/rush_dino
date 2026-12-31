//! Shared task details and review. The inbox and the optional Board poll independently.

mod model;
mod review;

use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{Icon, h_flex, scroll::ScrollableElement as _, text::TextViewStyle, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::{
    content_render::markdown::render_markdown,
    shell::{WINDOW_HEADER_HEIGHT, row_start, window_drag},
    state::{AppState, NavSection},
    theme::{
        self, ActiveRushTheme as _, KeyboardStop as _, RushTheme, TYPE_BODY, TYPE_SECONDARY,
        TypeScale as _, error_line, load_failed, loading_line, page_content_padding,
        toolbar_button, toolbar_title,
    },
    views::chat::avatar::render_bot_avatar,
};

use self::model::{Origin, Status, Task, delivery_label, file_label, lane, preview, same_request};

#[derive(Default)]
pub(crate) struct TaskFeed {
    tasks: Option<Vec<Task>>,
    loading: bool,
    error: Option<String>,
    selected: Option<String>,
    show_brief: bool,
    columns: [Column; 7],
    review_epoch: u64,
    show_history: bool,
    show_cancelled: bool,
}

#[derive(Default)]
struct Column {
    scroll: ScrollHandle,
    extra_cards: usize,
}

impl TaskFeed {
    fn selected_task(&self) -> Option<&Task> {
        let id = self.selected.as_ref()?;
        self.tasks.as_ref()?.iter().find(|t| &t.task_id == id)
    }

    fn missing_detail(&self) -> Option<&str> {
        self.selected_task()
            .filter(|t| {
                !t.detailed
                    && (t.review_mode.is_some() || (t.status == Status::Done && t.result.is_none()))
            })
            .map(|t| t.task_id.as_str())
    }

    fn replace_tasks(&mut self, mut tasks: Vec<Task>) {
        // List polls omit bulky results. Never carry a draft or its review across revisions.
        if let Some(id) = &self.selected
            && let Some(next) = tasks.iter_mut().find(|t| &t.task_id == id)
            && !next.detailed
            && let Some(old) = self.tasks.iter_mut().flatten().find(|t| &t.task_id == id)
            && old.revision == next.revision
            && old.status == next.status
            && old.mode == next.mode
            && old.review_mode == next.review_mode
            && old.reviewer_bot_id == next.reviewer_bot_id
        {
            if next.result.is_none() {
                next.result = old.result.take();
            }
            next.detailed = old.detailed;
            if next.reviews.is_empty() {
                next.reviews = std::mem::take(&mut old.reviews);
            }
        }
        self.tasks = Some(tasks);
        self.error = None;
    }
}

impl AppState {
    fn task_feed(&self) -> &TaskFeed {
        if self.active_section == NavSection::Board {
            &self.board
        } else {
            &self.task_inbox
        }
    }

    fn task_feed_mut(&mut self, board: bool) -> &mut TaskFeed {
        if board {
            &mut self.board
        } else {
            &mut self.task_inbox
        }
    }

    fn active_tasks_mut(&mut self) -> &mut TaskFeed {
        self.task_feed_mut(self.active_section == NavSection::Board)
    }

    pub(crate) fn needs_you_count(&self) -> usize {
        self.needs_you.len() + self.inbox_tasks().count()
    }

    fn inbox_tasks(&self) -> impl Iterator<Item = &Task> {
        self.task_inbox.tasks.iter().flatten().filter(|task| {
            task.user_review()
                || (task.status == Status::Waiting
                    && task
                        .question_id
                        .as_ref()
                        .is_some_and(|id| !self.needs_you.iter().any(|req| &req.request_id == id)))
        })
    }

    pub(crate) fn refresh_tasks(&mut self, cx: &mut Context<Self>) {
        self.poll_tasks(false, cx);
        if self.active_section == NavSection::Board && self.plugins.view_enabled("board") {
            self.poll_tasks(true, cx);
        }
    }

    fn poll_tasks(&mut self, board: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let generation = self.connection_generation;
        let feed = self.task_feed_mut(board);
        if feed.loading {
            return;
        }
        feed.loading = true;
        let epoch = feed.review_epoch;
        let detail = feed.missing_detail().map(str::to_owned);
        let view = if board { "board" } else { "questions" };
        let mut path = format!("/api/tasks?view={view}");
        if let Some(id) = &detail {
            path.push_str("&detail=");
            path.push_str(&crate::client::ApiClient::path_segment(id));
        }
        self.spawn_tokio(
            cx,
            async move { api.get::<Vec<Task>>(&path).await },
            move |state, result, cx| {
                if state.connection_generation != generation {
                    return;
                }
                let feed = state.task_feed_mut(board);
                feed.loading = false;
                if epoch != feed.review_epoch {
                    state.refresh_tasks(cx);
                    return;
                }
                match result {
                    Ok(mut tasks) => {
                        if let Some(task) = tasks
                            .iter_mut()
                            .find(|t| Some(t.task_id.as_str()) == detail.as_deref())
                        {
                            task.detailed = true;
                        }
                        feed.replace_tasks(tasks);
                        if feed.selected_task().is_none() {
                            feed.selected = None;
                        }
                        // Selection may have changed or completed while the poll was in flight.
                        if feed
                            .missing_detail()
                            .is_some_and(|id| Some(id) != detail.as_deref())
                        {
                            state.refresh_tasks(cx);
                        }
                    }
                    Err(error) => feed.error = Some(error.message),
                }
            },
        );
    }

    fn reply_scope(&self) -> String {
        self.active_bot_id
            .as_deref()
            .filter(|id| *id != "main")
            .map_or_else(
                || self.active_conversation_id.clone(),
                |id| format!("desktop-peer:{id}"),
            )
    }
}

/// Keep a stale selection visible until it is cleared, so a delayed draft cannot
/// silently turn into a new message after another client answers the question.
pub(crate) fn question_menu(
    app: &Entity<AppState>,
    composer: &Entity<crate::views::composer::Composer>,
    cx: &App,
) -> Option<AnyElement> {
    use crate::theme::{
        menu::{DropdownMenu as _, MenuItem},
        menu_button,
    };
    let state = app.read(cx);
    let scope = state.reply_scope();
    let mut options = state
        .task_inbox
        .tasks
        .iter()
        .flatten()
        .filter_map(|task| {
            let origin = task.origin.as_ref()?;
            if origin.channel != "desktop"
                || origin.conversation_id != scope
                || task.status != Status::Waiting
            {
                return None;
            }
            Some((
                task.question_id.clone()?,
                task.waiting_reason
                    .as_deref()
                    .and_then(preview)
                    .map_or_else(
                        || task.headline(),
                        |question| format!("{} — {question}", task.headline()),
                    ),
            ))
        })
        .collect::<Vec<_>>();
    let has_tasks = !options.is_empty();
    options.extend(
        state
            .selected_input_requests()
            .iter()
            .filter(|r| {
                r.computer.is_none()
                    && r.paused.is_none()
                    && r.conversation_id.as_deref() == Some(scope.as_str())
            })
            .map(|r| (r.request_id.clone(), r.payload.spec.title.clone())),
    );
    let draft_scope = state.chat_draft_scope()?;
    let selected = composer.read(cx).question();
    if selected.is_none() && !has_tasks && options.len() < 2 {
        return None;
    }
    let label = selected.map_or_else(
        || "Reply to Question…".to_owned(),
        |(_, name)| format!("Reply to {}", name.chars().take(40).collect::<String>()),
    );
    let chosen = selected.map(|(id, _)| id.clone());
    let composer = composer.clone();
    let app = app.clone();
    Some(
        menu_button("chat-question", label, cx.rush_theme())
            .dropdown_menu(move |menu, _, _| {
                let clear = app.clone();
                let clear_box = composer.clone();
                let clear_scope = draft_scope.clone();
                let menu = menu.item(MenuItem::new("Chat").checked(chosen.is_none()).on_click(
                    move |_, _, cx| {
                        clear_box
                            .update(cx, |editor, cx| editor.set_question(&clear_scope, None, cx));
                        clear.update(cx, |_, cx| {
                            cx.notify();
                        })
                    },
                ));
                options.iter().fold(menu, |menu, (id, name)| {
                    let app = app.clone();
                    let target = (id.clone(), name.clone());
                    let composer = composer.clone();
                    let draft_scope = draft_scope.clone();
                    menu.item(
                        MenuItem::new(name.clone())
                            .checked(chosen.as_ref() == Some(id))
                            .on_click(move |_, _, cx| {
                                composer.update(cx, |editor, cx| {
                                    editor.set_question(&draft_scope, Some(target.clone()), cx)
                                });
                                app.update(cx, |_, cx| {
                                    cx.notify();
                                })
                            }),
                    )
                })
            })
            .into_any_element(),
    )
}

fn state_label(task: &Task, rush: &RushTheme) -> Div {
    let (label, tone) = task.state();
    h_flex()
        .gap_1p5()
        .flex_shrink_0()
        .items_center()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(theme::status_dot(tone, rush))
        .child(label)
}

fn source_label(origin: &Origin, state: &AppState) -> String {
    let channel = match origin.channel.as_str() {
        "desktop" => "Direct chat",
        "group" => "Group chat",
        "telegram_dm" => "Telegram",
        "channel" => "Telegram channel",
        _ => "Original chat",
    };
    if origin.channel == "group"
        && state.active_group_id.as_ref() == Some(&origin.conversation_id)
        && let Some(title) = &state.active_group_title
    {
        return title.clone();
    }
    if origin.channel == "desktop"
        && let Some(title) = state
            .conversations
            .iter()
            .find(|c| c.id == origin.conversation_id)
            .and_then(|c| c.title.as_deref())
            .and_then(preview)
    {
        return title;
    }
    let bot = origin
        .reply_bot_id
        .as_deref()
        .and_then(|id| state.agents.iter().find(|a| a.matches_id(id)));
    match bot {
        Some(bot) => format!("{channel} with {}", bot.name),
        None => channel.to_owned(),
    }
}

pub(crate) fn inbox_rows(app: &Entity<AppState>, cx: &App) -> Vec<AnyElement> {
    app.read(cx)
        .inbox_tasks()
        .map(|task| task_row(app, task, true, cx))
        .collect()
}

fn task_row(app: &Entity<AppState>, task: &Task, inbox: bool, cx: &App) -> AnyElement {
    let rush = *cx.rush_theme();
    let state = app.read(cx);
    let agent = state
        .agents
        .iter()
        .find(|a| a.matches_id(&task.assignee_bot_id));
    let name = agent.map_or("Unavailable bot", |a| a.name.as_str());
    let id = task.task_id.clone();
    let app = app.clone();
    let row = theme::list_row().id(format!("board-task-{id}")).px_2();
    let summary = v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(
            div()
                .truncate()
                .type_size(TYPE_BODY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(task.headline_for(agent.map(|a| a.name.as_str()))),
        )
        .child(
            h_flex()
                .gap_3()
                .flex_wrap()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .when(!task.tracking(), |row| row.child(name.to_owned()))
                .when_some(task.delivery_status.as_deref(), |row, status| {
                    row.child(delivery_label(status))
                })
                .when_some(timestamp(task.due_at), |row, date| {
                    row.child(format!("Due {date}"))
                }),
        );
    theme::pick_row(row, false, &rush)
        .keyboard_stop()
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.focus_edge()))
        .when(!task.tracking(), |row| {
            row.child(render_bot_avatar(agent, &task.assignee_bot_id, 30., cx))
        })
        .child(summary)
        .child(state_label(task, &rush))
        .child(
            Icon::new(KitIcon::ChevronRight)
                .size(theme::ICON_MD)
                .text_color(rush.icon),
        )
        .on_click(move |_, _, cx| {
            if inbox {
                app.update(cx, |state, cx| {
                    state.close_needs_you(cx);
                    state.navigate(NavSection::Chat, cx);
                });
            }
            open_task(&app, &id, cx)
        })
        .into_any_element()
}

fn open_task(app: &Entity<AppState>, id: &str, cx: &mut App) {
    app.update(cx, |state, cx| {
        state.active_tasks_mut().selected = Some(id.to_owned());
        state.active_tasks_mut().show_brief = false;
        state.active_tasks_mut().show_history = false;
        if state.task_feed().missing_detail().is_some() {
            state.refresh_tasks(cx);
        }
        cx.notify();
    })
}

fn task_card(app: &Entity<AppState>, task: &Task, cx: &App) -> AnyElement {
    let rush = *cx.rush_theme();
    let agent = app
        .read(cx)
        .agents
        .iter()
        .find(|a| a.matches_id(&task.assignee_bot_id));
    let name = agent.map(|a| a.name.as_str());
    let id = task.task_id.clone();
    let app = app.clone();
    let card = v_flex()
        .id(format!("board-card-{id}"))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .p_3()
        .gap_3();
    let selected = app.read(cx).board.selected.as_ref() == Some(&id);
    theme::pick_row(card, selected, &rush)
        .when(!selected, |card| card.bg(rush.inset()))
        .keyboard_stop()
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(rush.focus_edge()))
        .child(
            div()
                .w_full()
                .line_clamp(3)
                .text_ellipsis()
                .type_size(TYPE_BODY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(task.headline_for(name)),
        )
        .when(!task.tracking(), |card| {
            card.child(
                h_flex()
                    .w_full()
                    .gap_1p5()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(render_bot_avatar(agent, &task.assignee_bot_id, 22., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(name.unwrap_or("Unavailable bot").to_owned()),
                    ),
            )
        })
        .when(task.state().0 != task.column().heading().0, |card| {
            card.child(state_label(task, &rush))
        })
        .when_some(
            task.delivery_status.as_deref().filter(|s| *s != "sent"),
            |card, status| {
                card.child(
                    h_flex()
                        .gap_1p5()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .when(task.needs_attention(), |row| {
                            row.child(theme::status_dot(theme::DotTone::Attention, &rush))
                        })
                        .child(delivery_label(status)),
                )
            },
        )
        .when_some(timestamp(task.due_at), |card, date| {
            card.child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(format!("Due {date}")),
            )
        })
        .on_click(move |_, _, cx| open_task(&app, &id, cx))
        .into_any_element()
}

const MIN_LANE: gpui::Pixels = gpui::px(166.);
const LANE_GAP: gpui::Pixels = gpui::px(12.);

fn kanban(app: &Entity<AppState>, tasks: &[Task], cx: &App) -> impl IntoElement {
    const PAGE: usize = 20;
    let rush = *cx.rush_theme();
    let board = &app.read(cx).board;
    let last = if board.show_cancelled {
        Status::Cancelled
    } else {
        Status::Done
    };
    h_flex()
        .id("board-columns")
        .flex_1()
        .min_h_0()
        .w_full()
        .items_start()
        .gap(LANE_GAP)
        .overflow_x_scroll()
        .children(
            [
                Status::Backlog,
                Status::Todo,
                Status::InProgress,
                Status::Waiting,
                Status::InReview,
                last,
            ]
            .into_iter()
            .filter(|status| {
                *status != Status::Backlog
                    || tasks.iter().any(|task| task.column() == Status::Backlog)
            })
            .map(|status| {
                let index = status as usize;
                let column = &board.columns[index];
                let cards = lane(tasks, status);
                let limit = PAGE + column.extra_cards;
                let (label, tone) = status.heading();
                let header = h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_1()
                    .py_2()
                    .child(theme::status_dot(tone, &rush))
                    .child(
                        div()
                            .type_size(TYPE_BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(label),
                    )
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(cards.len().to_string()),
                    );
                let list = v_flex()
                    .id(format!("board-column-{index}"))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap_2()
                    .overflow_y_scroll()
                    .track_scroll(&column.scroll)
                    .when(cards.is_empty(), |list| {
                        list.child(
                            div()
                                .p_3()
                                .rounded(theme::RADIUS_MD)
                                .bg(rush.inset())
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child("No tasks"),
                        )
                    })
                    .children(
                        cards
                            .iter()
                            .take(limit)
                            .map(|task| task_card(app, task, cx)),
                    )
                    .when(cards.len() > limit, |list| {
                        let app = app.clone();
                        list.child(
                            toolbar_button(format!("board-more-{index}"))
                                .label("Show More")
                                .on_click(move |_, _, cx| {
                                    app.update(cx, |state, cx| {
                                        state.board.columns[index].extra_cards += PAGE;
                                        cx.notify();
                                    })
                                }),
                        )
                    })
                    .vertical_scrollbar(&column.scroll);
                v_flex()
                    .flex_1()
                    .min_w(MIN_LANE)
                    .h_full()
                    .gap_1()
                    .child(header)
                    .child(list)
            }),
        )
}

fn timestamp(seconds: Option<i64>) -> Option<String> {
    let date = chrono::DateTime::from_timestamp(seconds?, 0)?;
    Some(
        date.with_timezone(&chrono::Local)
            .format("%b %-d, %Y %H:%M")
            .to_string(),
    )
}

fn task_detail(
    app: &Entity<AppState>,
    task: &Task,
    request: &[&Task],
    form: Option<AnyElement>,
    cx: &App,
) -> Div {
    let rush = *cx.rush_theme();
    let state = app.read(cx);
    let agent = state
        .agents
        .iter()
        .find(|a| a.matches_id(&task.assignee_bot_id));
    let name = agent.map_or("Unavailable bot", |a| a.name.as_str());
    let title = task.headline_for(agent.map(|a| a.name.as_str()));
    let mut facts = h_flex()
        .w_full()
        .flex_wrap()
        .gap_3()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .when_some(task.origin.as_ref(), |row, origin| {
            row.child(source_label(origin, state))
        })
        .when_some(task.delivery_status.as_deref(), |row, status| {
            row.child(delivery_label(status))
        });
    for (prefix, seconds) in [
        ("Created", task.created_at),
        ("Due", task.due_at),
        ("Resumes", task.wake_at),
    ] {
        if let Some(date) = timestamp(seconds) {
            facts = facts.child(format!("{prefix} {date}"));
        }
    }
    let mut body = v_flex().w_full().gap_4().text_color(rush.text).child(
        v_flex()
            .w_full()
            .gap_2()
            .child(theme::page_title(div()).child(title.clone()))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(!task.tracking(), |row| {
                        row.child(render_bot_avatar(agent, &task.assignee_bot_id, 26., cx))
                            .child(div().min_w_0().type_size(TYPE_BODY).child(name.to_owned()))
                    })
                    .child(state_label(task, &rush)),
            )
            .child(facts),
    );
    if task.status == Status::InReview {
        let reviewer = task
            .reviewer_bot_id
            .as_deref()
            .and_then(|id| state.agents.iter().find(|a| a.matches_id(id)));
        let label = if task.user_review() {
            format!("Awaiting your review of version {}", task.revision)
        } else {
            format!(
                "Version {} under review by {}",
                task.revision,
                reviewer.map_or("assigned bot", |bot| bot.name.as_str())
            )
        };
        body = body.child(
            div()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(label),
        );
    }
    let markdown = |part: &str, content: &str| {
        render_markdown(
            format!("board-{}-{part}", task.task_id).into(),
            content,
            rush,
            TextViewStyle::default(),
        )
    };
    if state.task_feed().loading && state.task_feed().missing_detail().is_some() {
        body = body.child(loading_line("Loading result…", &rush));
    }
    let waiting = if task.question_id.is_some() {
        "Question"
    } else {
        "Waiting Reason"
    };
    for (heading, content) in [
        (waiting, task.waiting_reason.as_deref()),
        ("Result", task.result.as_deref()),
    ] {
        if let Some(content) = content.filter(|text| !text.trim().is_empty()) {
            body = body.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(theme::detail_heading(heading, &rush))
                    .child(markdown(heading, content)),
            );
        }
    }
    if !task.outputs.is_empty() {
        body = body.child(theme::detail_heading("Saved Files", &rush));
        for (index, output) in task.outputs.iter().enumerate() {
            let label = file_label(&output.path);
            let mut row = h_flex()
                .gap_2()
                .w_full()
                .flex_wrap()
                .type_size(TYPE_SECONDARY);
            if let Some(space) = &output.space_id {
                let space = space.clone();
                let path = output.path.clone();
                let target = app.clone();
                row = row.child(
                    div()
                        .id(("board-output", index))
                        .keyboard_stop()
                        .text_color(rush.accent_text)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .focus_visible(move |s| s.bg(rush.selection))
                        .child(label)
                        .on_click(move |_, _, cx| {
                            target.update(cx, |state, cx| state.open_file(&space, &path, cx))
                        }),
                );
                if output.current.as_ref() != Some(&output.saved) {
                    row = row.child("Changed since this task saved it");
                }
            } else {
                row = row.child(label).child("Unavailable");
            }
            if !output.region.is_empty() {
                row = row.child(output.region.clone());
            }
            body = body.child(row);
        }
    }
    body = body.children(form);
    if let Some(criteria) = task
        .acceptance
        .as_deref()
        .filter(|s| !task.user_review() && !s.trim().is_empty())
    {
        body = body.child(
            v_flex()
                .w_full()
                .gap_2()
                .child(theme::detail_heading("Completion Criteria", &rush))
                .children(
                    review::criteria(criteria)
                        .map(|text| div().type_size(TYPE_BODY).child(text.to_owned())),
                ),
        );
    }
    if let Some(approved) = task
        .reviews
        .iter()
        .find(|r| r.revision == task.revision && r.approved_at.is_some())
    {
        let actor = approved
            .reviewer_bot_id
            .as_deref()
            .map(|id| {
                state
                    .agents
                    .iter()
                    .find(|a| a.matches_id(id))
                    .map_or("reviewer", |a| a.name.as_str())
            })
            .unwrap_or("you");
        body = body.child(
            div()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(if approved.mode == model::ReviewMode::Auto {
                    format!("Version {} completed automatically", approved.revision)
                } else {
                    format!("Version {} accepted by {actor}", approved.revision)
                }),
        );
    }
    if task.reviews.iter().any(|r| r.revision < task.revision) {
        let open = state.task_feed().show_history;
        let target = app.clone();
        body = body.child(
            theme::disclosure_row("board-history", "Review History", div(), open, &rush)
                .keyboard_stop()
                .focus_visible(move |s| s.bg(rush.selection))
                .on_click(move |_, _, cx| {
                    target.update(cx, |state, cx| {
                        state.active_tasks_mut().show_history = !state.task_feed().show_history;
                        cx.notify();
                    })
                }),
        );
        if open {
            for previous in task.reviews.iter().filter(|r| r.revision < task.revision) {
                body = body.child(
                    div()
                        .type_size(TYPE_BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Version {}", previous.revision)),
                );
                if let Some(note) = &previous.feedback {
                    body = body.child(div().type_size(TYPE_BODY).child(note.clone()));
                }
                body = body.child(markdown(
                    &format!("previous-{}", previous.revision),
                    &previous.result,
                ));
            }
        }
    }
    if title != task.goal.trim() || !task.files.is_empty() {
        let open = state.task_feed().show_brief;
        let show = app.clone();
        let mut brief = v_flex().w_full().gap_2().child(
            theme::disclosure_row("board-brief", "Task Brief", div(), open, &rush)
                .keyboard_stop()
                .focus_visible(move |s| s.bg(rush.selection))
                .on_click(move |_, _, cx| {
                    show.update(cx, |state, cx| {
                        state.active_tasks_mut().show_brief = !state.task_feed().show_brief;
                        cx.notify();
                    })
                }),
        );
        if open {
            brief = brief
                .when(title != task.goal.trim(), |col| {
                    col.child(markdown("brief", &task.goal))
                })
                .children(task.files.iter().enumerate().map(|(ix, path)| {
                    let label = file_label(path);
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(if label == "Attachment" {
                            format!("Attachment {}", ix + 1)
                        } else {
                            label
                        })
                }));
        }
        body = body.child(brief);
    }
    for (heading, ids) in [
        ("Required Inputs", Some(&task.depends_on)),
        ("References", Some(&task.reference_ids)),
        ("Same Request", None),
    ] {
        let mut related = request
            .iter()
            .filter(|other| {
                other.task_id != task.task_id
                    && match ids {
                        Some(ids) => ids.contains(&other.task_id),
                        None => {
                            !task.depends_on.contains(&other.task_id)
                                && !task.reference_ids.contains(&other.task_id)
                        }
                    }
            })
            .peekable();
        if related.peek().is_some() {
            body = body.child(
                v_flex()
                    .w_full()
                    .child(theme::detail_heading(heading, &rush))
                    .children(related.map(|other| task_row(app, other, false, cx))),
            );
        }
    }
    body
}

fn drawer_width(page: gpui::Pixels) -> gpui::Pixels {
    (page * 0.36)
        .clamp(gpui::px(420.), gpui::px(560.))
        .min(page)
}

fn task_drawer(
    app: &Entity<AppState>,
    task: &Task,
    tasks: &[Task],
    form: Option<AnyElement>,
    cx: &App,
) -> Div {
    let rush = *cx.rush_theme();
    let mut header = h_flex()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl_5()
        .pr_2()
        .gap_2()
        .child(
            toolbar_title(div())
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rush.text)
                .child("Task Details"),
        );
    if let Some(origin) = task.origin.as_ref()
        && matches!(origin.channel.as_str(), "desktop" | "group")
    {
        let group = origin.channel == "group";
        let conversation = origin.conversation_id.clone();
        let app = app.clone();
        header = header.child(
            toolbar_button("board-chat")
                .label(if group { "Open Group" } else { "Open Chat" })
                .on_click(move |_, _, cx| {
                    app.update(cx, |state, cx| {
                        state.active_tasks_mut().selected = None;
                        if group {
                            state.open_group_chat(conversation.clone(), cx);
                        } else if let Some(bot) = conversation.strip_prefix("desktop-peer:") {
                            state.open_bot_chat(bot.to_owned(), cx);
                        } else {
                            state.select_bot(Some("main".to_owned()), cx);
                            state.select_conversation(conversation.clone(), cx);
                            state.navigate(NavSection::Chat, cx);
                        }
                    })
                }),
        );
    }

    let close = app.clone();
    header = header.child(
        crate::shell::header_icon_button("board-close", KitIcon::X, "Close").on_click(
            move |_, _, cx| {
                close.update(cx, |state, cx| {
                    state.active_tasks_mut().selected = None;
                    cx.notify();
                });
            },
        ),
    );
    let group = same_request(tasks, task);
    v_flex()
        .size_full()
        .occlude()
        .bg(rush.raised)
        .shadow(rush.shadow_float())
        .child(header)
        .child(
            div()
                .id(format!("board-detail-{}", task.task_id))
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .px_5()
                        .pt_2()
                        .pb_5()
                        .child(task_detail(app, task, &group, form, cx)),
                ),
        )
}

pub(crate) fn chat_with_review(
    chat: AnyElement,
    app: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let form = review::form(app, window, cx);
    let state = app.read(cx);
    let feed = &state.task_inbox;
    let Some((task, tasks)) = feed.selected_task().zip(feed.tasks.as_deref()) else {
        return chat;
    };
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(chat)
        .child(
            div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(drawer_width(crate::shell::page_width(state, window)))
                .child(task_drawer(app, task, tasks, form, cx)),
        )
        .into_any_element()
}

pub(crate) fn render_board(
    app: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let open = app.read(cx).board.selected_task().is_some();
    let share = theme::side_panel_share("board-inspector", open, window, cx);
    let form = review::form(app, window, cx);
    let state = app.read(cx);
    let padding = page_content_padding(window);
    let board = &state.board;
    let selected = board.selected_task();
    let mut header = h_flex()
        .h(WINDOW_HEADER_HEIGHT)
        .gap_2()
        .flex_shrink_0()
        .pl(row_start(padding, state, window))
        .pr(padding);
    header = header.child(toolbar_title(div()).text_color(rush.text).child("Board"));
    header = header.child(window_drag(div().id("board-drag")).flex_1().h_full());
    if board.show_cancelled
        || board
            .tasks
            .iter()
            .flatten()
            .any(|task| task.status == Status::Cancelled)
    {
        let app = app.clone();
        header = header.child(
            toolbar_button("board-cancelled")
                .label(if board.show_cancelled {
                    "Show Done"
                } else {
                    "Show Cancelled"
                })
                .on_click(move |_, _, cx| {
                    app.update(cx, |state, cx| {
                        state.board.show_cancelled = !state.board.show_cancelled;
                        cx.notify();
                    })
                }),
        );
    }
    let body = match board.tasks.as_deref() {
        None | Some([]) if board.error.is_some() => {
            let app = app.clone();
            load_failed(
                "board-retry",
                "Couldn’t load tasks",
                board.error.as_deref().unwrap_or_default(),
                move |_, _, cx| app.update(cx, |s, cx| s.refresh_tasks(cx)),
                &rush,
            )
            .into_any_element()
        }
        None => div()
            .p(padding)
            .child(loading_line("Loading tasks…", &rush))
            .into_any_element(),
        Some(tasks) => {
            let content = v_flex()
                .w_full()
                .p(padding)
                .gap_3()
                .when_some(board.error.as_ref(), |col, e| {
                    col.child(error_line(e, &rush))
                });
            content
                .h_full()
                .pt_1()
                .when(tasks.is_empty(), |body| {
                    body.child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child("Ask a bot in chat to track work here."),
                    )
                })
                .child(kanban(app, tasks, cx))
                .into_any_element()
        }
    };
    let drawer = selected
        .zip(board.tasks.as_deref())
        .and_then(|(task, tasks)| {
            theme::side_panel(
                share,
                drawer_width(crate::shell::page_width(state, window)),
                task_drawer(app, task, tasks, form, cx),
            )
        });
    // The board stays in normal flow. Only the drawer moves during the transition.
    v_flex()
        .relative()
        .size_full()
        .overflow_hidden()
        .child(header)
        .child(div().flex_1().min_h_0().child(body))
        .when_some(drawer, |page, drawer| {
            page.child(drawer.absolute().top_0().right_0().bottom_0())
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_width_stays_readable_and_inside_the_page() {
        use gpui::px;
        assert_eq!(drawer_width(px(960.)), px(420.));
        assert_eq!(drawer_width(px(1700.)), px(560.));
        assert_eq!(drawer_width(px(380.)), px(380.));
    }

    fn row(id: &str, result: Option<&str>) -> Task {
        serde_json::from_value(serde_json::json!({
            "taskId": id, "assigneeBotId": "main", "goal": "Review",
            "status": "done", "result": result,
        }))
        .unwrap()
    }

    #[test]
    fn revision_change_invalidates_review_and_draft() {
        let mut board = TaskFeed {
            selected: Some("a".into()),
            ..TaskFeed::default()
        };
        let mut draft = row("a", Some("old"));
        draft.status = Status::InReview;
        draft.review_mode = Some(model::ReviewMode::User);
        draft.detailed = true;
        board.replace_tasks(vec![draft]);
        let mut next = row("a", None);
        next.status = Status::InReview;
        next.revision = 2;
        next.review_mode = Some(model::ReviewMode::User);
        board.replace_tasks(vec![next]);
        assert_eq!(board.missing_detail(), Some("a"));
        assert!(board.selected_task().unwrap().result.is_none());
    }

    #[test]
    fn polling_keeps_only_the_open_result() {
        let mut board = TaskFeed {
            selected: Some("a".into()),
            ..TaskFeed::default()
        };
        board.replace_tasks(vec![row("a", None)]);
        assert_eq!(board.missing_detail(), Some("a"));
        board.replace_tasks(vec![row("a", Some("first"))]);
        board.replace_tasks(vec![row("b", None), row("a", None)]);
        assert_eq!(
            board.selected_task().unwrap().result.as_deref(),
            Some("first")
        );
        assert_eq!(board.missing_detail(), None);
        board.selected = Some("b".into());
        board.replace_tasks(vec![row("a", None), row("b", None)]);
        assert_eq!(board.missing_detail(), Some("b"));
    }
}
