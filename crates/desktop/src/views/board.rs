//! Read-only projection of server tasks. Only the original chat can change work.

mod model;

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
        TypeScale as _, error_line, load_failed, loading_line, notice, page_content_padding,
        section_heading, toolbar_button, toolbar_title,
    },
    views::chat::avatar::render_bot_avatar,
};

use self::model::{Origin, Request, Status, Task, delivery_label, file_label, preview, requests};

#[derive(Default)]
pub(crate) struct Board {
    tasks: Option<Vec<Task>>,
    questions: Vec<Task>,
    loading_questions: bool,
    loading: bool,
    error: Option<String>,
    selected: Option<String>,
    show_brief: bool,
    list_scroll: ScrollHandle,
    extra_requests: usize,
}

impl Board {
    fn selected_task(&self) -> Option<&Task> {
        let id = self.selected.as_ref()?;
        self.tasks.as_ref()?.iter().find(|t| &t.task_id == id)
    }

    fn missing_result(&self) -> Option<&str> {
        self.selected_task()
            .filter(|t| t.status == Status::Done && t.result.is_none())
            .map(|t| t.task_id.as_str())
    }

    fn replace_tasks(&mut self, mut tasks: Vec<Task>) {
        // Completed tasks cannot be revised. Keep only the open result across status polls.
        if let Some(id) = &self.selected
            && let Some(next) = tasks.iter_mut().find(|t| &t.task_id == id)
            && next.status == Status::Done
            && next.result.is_none()
            && let Some(old) = self.tasks.iter_mut().flatten().find(|t| &t.task_id == id)
        {
            next.result = old.result.take();
        }
        self.tasks = Some(tasks);
        self.error = None;
    }
}

impl AppState {
    pub(crate) fn refresh_board(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.connection_generation;
        // Chat and Board requests can overlap when navigating between them.
        if self.active_section == NavSection::Chat {
            if self.board.loading_questions {
                return;
            }
            self.board.loading_questions = true;
            self.spawn_tokio(
                cx,
                async move { api.get::<Vec<Task>>("/api/tasks?view=questions").await },
                move |state, result, _| {
                    if state.connection_generation != generation {
                        return;
                    }
                    state.board.loading_questions = false;
                    if let Ok(questions) = result {
                        state.board.questions = questions;
                    }
                },
            );
            return;
        }
        if self.active_section != NavSection::Board || self.board.loading {
            return;
        }
        self.board.loading = true;
        let detail = self.board.missing_result().map(str::to_owned);
        let path = match detail.as_deref() {
            Some(id) => format!(
                "/api/tasks?view=board&detail={}",
                crate::client::ApiClient::path_segment(id)
            ),
            None => "/api/tasks?view=board".to_owned(),
        };
        self.spawn_tokio(
            cx,
            async move { api.get::<Vec<Task>>(&path).await },
            move |state, result, cx| {
                if state.connection_generation != generation {
                    return;
                }
                state.board.loading = false;
                match result {
                    Ok(tasks) => {
                        state.board.replace_tasks(tasks);
                        // Selection may have changed or completed while the poll was in flight.
                        if state
                            .board
                            .missing_result()
                            .is_some_and(|id| Some(id) != detail.as_deref())
                        {
                            state.refresh_board(cx);
                        }
                    }
                    Err(error) => state.board.error = Some(error.message),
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
        .board
        .questions
        .iter()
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

fn task_row(app: &Entity<AppState>, task: &Task, cx: &App) -> AnyElement {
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
                .child(name.to_owned())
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
        .child(render_bot_avatar(agent, &task.assignee_bot_id, 30., cx))
        .child(summary)
        .child(state_label(task, &rush))
        .child(
            Icon::new(KitIcon::ChevronRight)
                .size(theme::ICON_MD)
                .text_color(rush.icon),
        )
        .on_click(move |_, _, cx| {
            app.update(cx, |state, cx| {
                state.board.selected = Some(id.clone());
                state.board.show_brief = false;
                if state.board.missing_result().is_some() {
                    state.refresh_board(cx);
                }
                cx.notify();
            })
        })
        .into_any_element()
}

fn task_list(app: &Entity<AppState>, tasks: &[Task], cx: &App) -> Div {
    let rush = cx.rush_theme();
    let state = app.read(cx);
    let mut list = v_flex().w_full().gap_2();
    let mut section = None;
    // Limit eager GPUI layout to a page at a time. Keep a whole request on one page.
    const PAGE: usize = 40;
    let limit = PAGE + state.board.extra_requests;
    let groups = requests(tasks);
    let more = groups.len() > limit;
    for request in groups.into_iter().take(limit) {
        if section != Some(request.section) {
            list = list.child(
                section_heading(div())
                    .pt_2()
                    .text_color(rush.text_muted)
                    .child(request.section.label()),
            );
            section = Some(request.section);
        }
        let mut group = v_flex().w_full();
        if request.tasks.len() > 1 {
            let done = request
                .tasks
                .iter()
                .filter(|t| t.status == Status::Done)
                .count();
            group = group.child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .justify_between()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .when_some(request.tasks[0].origin.as_ref(), |row, origin| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(source_label(origin, state)),
                        )
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(format!("{done} of {} done", request.tasks.len())),
                    ),
            );
        }
        for task in request.tasks {
            group = group.child(
                div()
                    .w_full()
                    .when(task.parent_task_id.is_some(), |row| {
                        row.pl(theme::ROW_NAME_INSET)
                    })
                    .child(task_row(app, task, cx)),
            );
        }
        list = list.child(group);
    }
    if more {
        let app = app.clone();
        list = list.child(
            h_flex().child(
                theme::secondary_button("board-more")
                    .label("Show More Requests")
                    .on_click(move |_, _, cx| {
                        app.update(cx, |state, cx| {
                            state.board.extra_requests += PAGE;
                            cx.notify();
                        })
                    }),
            ),
        );
    }
    list
}

fn timestamp(seconds: Option<i64>) -> Option<String> {
    let date = chrono::DateTime::from_timestamp(seconds?, 0)?;
    Some(
        date.with_timezone(&chrono::Local)
            .format("%b %-d, %Y %H:%M")
            .to_string(),
    )
}

fn task_detail(app: &Entity<AppState>, task: &Task, request: &Request<'_>, cx: &App) -> Div {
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
                    .child(render_bot_avatar(agent, &task.assignee_bot_id, 26., cx))
                    .child(div().min_w_0().type_size(TYPE_BODY).child(name.to_owned()))
                    .child(state_label(task, &rush)),
            )
            .child(facts),
    );
    let markdown = |part: &str, content: &str| {
        render_markdown(
            format!("board-{}-{part}", task.task_id).into(),
            content,
            rush,
            TextViewStyle::default(),
        )
    };
    if state.board.loading && state.board.missing_result().is_some() {
        body = body.child(loading_line("Loading result…", &rush));
    }
    let waiting = if task.question_id.is_some() {
        "Question"
    } else {
        "Waiting Reason"
    };
    for (heading, content) in [
        (waiting, task.waiting_reason.as_deref()),
        ("Completion Criteria", task.acceptance.as_deref()),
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
    if title != task.goal.trim() || !task.files.is_empty() {
        let open = state.board.show_brief;
        let show = app.clone();
        let mut brief = v_flex().w_full().gap_2().child(
            theme::disclosure_row("board-brief", "Task Brief", div(), open, &rush)
                .keyboard_stop()
                .focus_visible(move |s| s.bg(rush.selection))
                .on_click(move |_, _, cx| {
                    show.update(cx, |state, cx| {
                        state.board.show_brief = !state.board.show_brief;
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
            .tasks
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
                    .children(related.map(|other| task_row(app, other, cx))),
            );
        }
    }
    body
}

pub(crate) fn render(app: &Entity<AppState>, window: &Window, cx: &App) -> AnyElement {
    let rush = *cx.rush_theme();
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
    if selected.is_some() {
        let back = app.clone();
        header = header.child(
            toolbar_button("board-back", &rush)
                .icon(KitIcon::ChevronLeft)
                .label("Board")
                .on_click(move |_, _, cx| {
                    back.update(cx, |state, cx| {
                        state.board.selected = None;
                        cx.notify();
                    })
                }),
        );
    } else {
        header = header.child(toolbar_title(div()).text_color(rush.text).child("Board"));
    }
    header = header.child(window_drag(div().id("board-drag")).flex_1().h_full());
    if let Some(origin) = selected.and_then(|task| task.origin.as_ref())
        && matches!(origin.channel.as_str(), "desktop" | "group")
    {
        let group = origin.channel == "group";
        let conversation = origin.conversation_id.clone();
        let app = app.clone();
        header = header.child(
            toolbar_button("board-chat", &rush)
                .label(if group { "Open Group" } else { "Open Chat" })
                .on_click(move |_, _, cx| {
                    app.update(cx, |state, cx| {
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
    let body = match board.tasks.as_deref() {
        None | Some([]) if board.error.is_some() => {
            let app = app.clone();
            load_failed(
                "board-retry",
                "Couldn’t load tasks",
                board.error.as_deref().unwrap_or_default(),
                move |_, _, cx| app.update(cx, |s, cx| s.refresh_board(cx)),
                &rush,
            )
            .into_any_element()
        }
        None => div()
            .p(padding)
            .child(loading_line("Loading tasks…", &rush))
            .into_any_element(),
        Some([]) => notice(
            "No tasks yet",
            "Ask a bot in chat to track work here.",
            None,
            &rush,
        )
        .into_any_element(),
        Some(tasks) => {
            let content = v_flex()
                .w_full()
                .p(padding)
                .gap_3()
                .when_some(board.error.as_ref(), |col, e| {
                    col.child(error_line(e, &rush))
                });
            if let Some(task) = selected
                && let Some(group) = requests(tasks)
                    .into_iter()
                    .find(|g| g.tasks.iter().any(|t| t.task_id == task.task_id))
            {
                div()
                    .id(format!("board-detail-{}", task.task_id))
                    .size_full()
                    .overflow_y_scrollbar()
                    .child(content.child(task_detail(app, task, &group, cx)))
                    .into_any_element()
            } else {
                div()
                    .id("board-list")
                    .relative()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&board.list_scroll)
                    .child(content.child(task_list(app, tasks, cx)))
                    .vertical_scrollbar(&board.list_scroll)
                    .into_any_element()
            }
        }
    };
    v_flex()
        .size_full()
        .child(header)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, result: Option<&str>) -> Task {
        serde_json::from_value(serde_json::json!({
            "taskId": id, "assigneeBotId": "main", "goal": "Review",
            "status": "done", "result": result,
        }))
        .unwrap()
    }

    #[test]
    fn polling_keeps_only_the_open_result_and_leaves_chat_questions_alone() {
        let mut board = Board {
            selected: Some("a".into()),
            questions: vec![row("question", None)],
            ..Board::default()
        };
        board.replace_tasks(vec![row("a", None)]);
        assert_eq!(board.missing_result(), Some("a"));
        board.replace_tasks(vec![row("a", Some("first"))]);
        board.replace_tasks(vec![row("b", None), row("a", None)]);
        assert_eq!(
            board.selected_task().unwrap().result.as_deref(),
            Some("first")
        );
        assert_eq!(board.missing_result(), None);
        board.selected = Some("b".into());
        board.replace_tasks(vec![row("a", None), row("b", None)]);
        assert_eq!(board.missing_result(), Some("b"));
        assert_eq!(board.questions[0].task_id, "question");
    }
}
