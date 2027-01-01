//! Shared team tasks page backed by `/api/tasks`.

mod model;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _, h_flex,
    input::{Input, InputState, TextareaState},
    scroll::ScrollableElement as _,
    text::TextViewStyle,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::json;

use crate::{
    models::agent_display_name,
    render::markdown::render_markdown,
    shell::{WINDOW_HEADER_HEIGHT, row_start, window_drag},
    state::{AppState, NavSection},
    theme::{
        ActiveRushTheme as _, DialogWidth, KeyboardStop as _, RADIUS_MD, RushTheme, TYPE_BODY,
        TYPE_SECONDARY, TagTone, TypeScale as _, action_icon, cancel_button, destructive_button,
        detail_heading, dialog_footer, dialog_frame, dialog_title, error_line, field_area,
        field_control, form_field, kv_row, load_failed, loading_line, notice, page_content_padding,
        primary_button, secondary_button, status_dot, tag, toolbar_primary, toolbar_title,
    },
    views::chat::avatar::render_bot_avatar,
};

use self::model::{STATUS_GROUPS, Task, TaskListResponse, TaskStatus, split_csv, tasks_in_status};

#[derive(Default)]
pub(crate) struct TaskFeed {
    tasks: Option<Vec<Task>>,
    loading: bool,
    mutating: bool,
    error: Option<String>,
    selected: Option<String>,
}

impl TaskFeed {
    fn selected_task(&self) -> Option<&Task> {
        let id = self.selected.as_ref()?;
        self.tasks.as_ref()?.iter().find(|t| &t.id == id)
    }

    fn replace_tasks(&mut self, tasks: Vec<Task>) {
        if let Some(sel) = &self.selected
            && !tasks.iter().any(|t| &t.id == sel)
        {
            self.selected = None;
        }
        if self.selected.is_none() {
            self.selected = tasks.first().map(|t| t.id.clone());
        }
        self.tasks = Some(tasks);
        self.error = None;
    }
}

impl AppState {
    pub(crate) fn refresh_tasks(&mut self, cx: &mut Context<Self>) {
        if self.active_section == NavSection::Tasks {
            self.poll_tasks(cx);
        }
    }

    fn poll_tasks(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.connection_generation;
        if self.board.loading {
            return;
        }
        self.board.loading = true;
        self.spawn_tokio(
            cx,
            async move { api.get::<TaskListResponse>("/api/tasks").await },
            move |state, result, cx| {
                if state.connection_generation != generation {
                    return;
                }
                state.board.loading = false;
                match result {
                    Ok(resp) => state.board.replace_tasks(resp.items),
                    Err(err) => state.board.error = Some(err.message),
                }
                cx.notify();
            },
        );
    }

    fn cancel_task(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.connection_generation;
        self.board.mutating = true;
        let path = format!(
            "/api/tasks/{}/cancel",
            crate::client::ApiClient::path_segment(&id)
        );
        self.spawn_tokio(
            cx,
            async move { api.post_json::<serde_json::Value>(&path, None).await },
            move |state, result, cx| {
                if state.connection_generation != generation {
                    return;
                }
                state.board.mutating = false;
                if let Err(err) = result {
                    state.board.error = Some(err.message);
                } else {
                    state.poll_tasks(cx);
                }
                cx.notify();
            },
        );
    }

    fn delete_task(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let generation = self.connection_generation;
        self.board.mutating = true;
        let path = format!("/api/tasks/{}", crate::client::ApiClient::path_segment(&id));
        self.spawn_tokio(
            cx,
            async move {
                api.send_json::<serde_json::Value>(Method::DELETE, &path, None)
                    .await
            },
            move |state, result, cx| {
                if state.connection_generation != generation {
                    return;
                }
                state.board.mutating = false;
                if let Err(err) = result {
                    state.board.error = Some(err.message);
                } else {
                    if state.board.selected.as_deref() == Some(id.as_str()) {
                        state.board.selected = None;
                    }
                    state.poll_tasks(cx);
                }
                cx.notify();
            },
        );
    }
}

/// Renders the Tasks page inside the desktop shell.
pub(crate) fn render_board<V: 'static>(
    app_state: &Entity<AppState>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let padding = page_content_padding(window);
    let state = app_state.read(cx);
    let loading = state.board.loading;
    let error = state.board.error.clone();
    let tasks = state.board.tasks.clone();
    let selected = state.board.selected_task().cloned();
    let mutating = state.board.mutating;
    let agents = state.agents.clone();
    let header_left = row_start(padding, state, window);

    let app_refresh = app_state.clone();
    let app_new = app_state.clone();
    let header = h_flex()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .w_full()
        .items_center()
        .justify_between()
        .pl(header_left)
        .pr(padding)
        .child(
            window_drag(div().id("tasks-header-drag"))
                .child(toolbar_title(div()).text_color(rush.text).child("Tasks")),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    action_icon("tasks-refresh", KitIcon::RotateCw, "Refresh tasks")
                        .disabled(loading)
                        .on_click(move |_, _, cx| {
                            app_refresh.update(cx, |s, cx| s.poll_tasks(cx));
                        }),
                )
                .child(toolbar_primary("tasks-new").label("New Task…").on_click(
                    move |_, window, cx| {
                        open_new_task_dialog(app_new.clone(), window, cx);
                    },
                )),
        );

    let content: AnyElement = match (&tasks, &error) {
        (None, Some(err)) => {
            let app = app_state.clone();
            load_failed(
                "tasks-retry",
                "Could not load tasks",
                err,
                move |_, _, cx| app.update(cx, |s, cx| s.poll_tasks(cx)),
                &rush,
            )
            .p(padding)
            .into_any_element()
        }
        (None, None) => div()
            .p(padding)
            .child(loading_line("Loading tasks…", &rush))
            .into_any_element(),
        (Some(list), _) if list.is_empty() => {
            let app = app_state.clone();
            notice(
                "No tasks yet",
                "Open a task with a clear scope so idle peers can pick it up, or ask a bot in chat to plan work.",
                Some(
                    primary_button("tasks-empty-new")
                        .label("New Task…")
                        .on_click(move |_, window, cx| {
                            open_new_task_dialog(app.clone(), window, cx);
                        })
                        .into_any_element(),
                ),
                &rush,
            )
            .p(padding)
            .into_any_element()
        }
        (Some(list), _) => {
            let list_col = render_task_list(
                app_state,
                list,
                selected.as_ref().map(|t| t.id.as_str()),
                &agents,
                padding,
                &rush,
            );
            let detail_col = selected.as_ref().map(|task| {
                render_task_detail(app_state, task, list, &agents, mutating, padding, &rush, cx)
            });
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(list_col)
                .when_some(detail_col, |row, detail| row.child(detail))
                .into_any_element()
        }
    };

    v_flex()
        .size_full()
        .bg(rush.canvas)
        .child(header)
        .when_some(error.filter(|_| tasks.is_some()), |col, err| {
            col.child(div().px(padding).pb_2().child(error_line(&err, &rush)))
        })
        .child(div().flex_1().min_h_0().w_full().child(content))
        .into_any_element()
}

fn render_task_list(
    app_state: &Entity<AppState>,
    tasks: &[Task],
    selected_id: Option<&str>,
    agents: &[crate::models::AgentSummary],
    padding: gpui::Pixels,
    rush: &RushTheme,
) -> AnyElement {
    let mut sections = v_flex().w_full().gap_5().pb(padding);
    for status in STATUS_GROUPS {
        let group = tasks_in_status(tasks, status);
        if group.is_empty() {
            continue;
        }
        let count = group.len();
        let mut rows = v_flex().w_full().gap_1();
        for task in group {
            let is_selected = selected_id == Some(task.id.as_str());
            rows = rows.child(render_task_row(app_state, task, is_selected, agents, rush));
        }
        sections = sections.child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(status_dot(status.dot_tone(), rush))
                        .child(detail_heading(
                            format!("{} ({count})", status.label()),
                            rush,
                        )),
                )
                .child(rows),
        );
    }

    div()
        .id("tasks-list-column")
        .w(px(360.0))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(rush.hair)
        .overflow_y_scrollbar()
        .px(padding)
        .pt_2()
        .child(sections)
        .into_any_element()
}

fn render_task_row(
    app_state: &Entity<AppState>,
    task: &Task,
    selected: bool,
    agents: &[crate::models::AgentSummary],
    rush: &RushTheme,
) -> AnyElement {
    let app = app_state.clone();
    let id = task.id.clone();
    let assignee = task
        .assigned_to
        .as_deref()
        .map(|bot| agent_display_name(bot, agents).to_owned())
        .unwrap_or_else(|| "Unassigned".to_owned());
    let hover_bg = rush.fill;
    let selected_bg = rush.selection;

    h_flex()
        .id(SharedString::from(format!("task-row-{}", task.id)))
        .keyboard_stop()
        .w_full()
        .px_2p5()
        .py_2()
        .gap_2()
        .items_center()
        .justify_between()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .when(selected, |el| el.bg(selected_bg))
        .hover(move |s| s.bg(if selected { selected_bg } else { hover_bg }))
        .on_click(move |_, _, cx| {
            app.update(cx, |s, cx| {
                s.board.selected = Some(id.clone());
                cx.notify();
            });
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .type_size(TYPE_BODY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .truncate()
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .truncate()
                        .child(assignee),
                ),
        )
        .when(task.priority != model::TaskPriority::Normal, |el| {
            el.child(tag(task.priority.label(), task.priority.tag_tone(), rush))
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_task_detail<V: 'static>(
    app_state: &Entity<AppState>,
    task: &Task,
    all_tasks: &[Task],
    agents: &[crate::models::AgentSummary],
    mutating: bool,
    padding: gpui::Pixels,
    rush: &RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let md_style = TextViewStyle::default();
    let assignee_el: AnyElement = match &task.assigned_to {
        Some(bot_id) => {
            let name = agent_display_name(bot_id, agents).to_owned();
            let agent = agents.iter().find(|a| a.matches_id(bot_id));
            h_flex()
                .items_center()
                .gap_1p5()
                .child(render_bot_avatar(agent, bot_id, 18.0, cx))
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(name),
                )
                .into_any_element()
        }
        None => div()
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text_muted)
            .child("Open for peers")
            .into_any_element(),
    };

    let creator_name = if task.created_by == "user" || task.created_by.is_empty() {
        "You".to_owned()
    } else {
        agent_display_name(&task.created_by, agents).to_owned()
    };

    let dep_labels: Vec<String> = task
        .depends_on
        .iter()
        .map(|dep_id| {
            all_tasks
                .iter()
                .find(|t| &t.id == dep_id)
                .map(|t| format!("{} ({})", t.title, t.status.label()))
                .unwrap_or_else(|| dep_id.clone())
        })
        .collect();

    let app_cancel = app_state.clone();
    let cancel_id = task.id.clone();
    let app_delete = app_state.clone();
    let delete_id = task.id.clone();

    let mut body = v_flex()
        .w_full()
        .max_w(px(720.0))
        .gap_4()
        .pb(padding)
        .child(
            h_flex()
                .w_full()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .type_size(crate::theme::TYPE_HEADLINE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(task.title.clone()),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(status_dot(task.status.dot_tone(), rush))
                                .child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(task.status.label()),
                                )
                                .child(tag(task.priority.label(), task.priority.tag_tone(), rush)),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .when(task.status.can_cancel(), |el| {
                            el.child(
                                secondary_button("task-detail-cancel")
                                    .label("Cancel Task")
                                    .disabled(mutating)
                                    .on_click(move |_, _, cx| {
                                        app_cancel.update(cx, |s, cx| {
                                            s.cancel_task(cancel_id.clone(), cx);
                                        });
                                    }),
                            )
                        })
                        .child(
                            destructive_button("task-detail-delete")
                                .label("Delete")
                                .disabled(mutating)
                                .on_click(move |_, _, cx| {
                                    app_delete.update(cx, |s, cx| {
                                        s.delete_task(delete_id.clone(), cx);
                                    });
                                }),
                        ),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(kv_row("Assigned to", assignee_el, rush))
                .child(kv_row(
                    "Created by",
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(creator_name),
                    rush,
                ))
                .when(!task.tags.is_empty(), |col| {
                    let tags_row = h_flex().flex_wrap().gap_1p5().children(
                        task.tags
                            .iter()
                            .map(|t| tag(t.clone(), TagTone::Neutral, rush)),
                    );
                    col.child(kv_row("Tags", tags_row, rush))
                })
                .when(!dep_labels.is_empty(), |col| {
                    col.child(kv_row(
                        "Depends on",
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(dep_labels.join(", ")),
                        rush,
                    ))
                })
                .when(!task.resources.is_empty(), |col| {
                    col.child(kv_row(
                        "Locked resources",
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(task.resources.join(", ")),
                        rush,
                    ))
                }),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(detail_heading("Scope", rush))
                .child(render_markdown(
                    SharedString::from(format!("task-scope-{}", task.id)),
                    &task.scope,
                    *rush,
                    md_style.clone(),
                )),
        );

    if !task.acceptance_criteria.trim().is_empty() {
        body = body.child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(detail_heading("Acceptance Criteria", rush))
                .child(render_markdown(
                    SharedString::from(format!("task-criteria-{}", task.id)),
                    &task.acceptance_criteria,
                    *rush,
                    md_style.clone(),
                )),
        );
    }

    if let Some(err) = task.error.as_deref().filter(|s| !s.trim().is_empty()) {
        body = body.child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(detail_heading(
                    if task.status == TaskStatus::Blocked {
                        "Blocker"
                    } else {
                        "Error"
                    },
                    rush,
                ))
                .child(error_line(err, rush)),
        );
    }

    if let Some(result) = task.result.as_deref().filter(|s| !s.trim().is_empty()) {
        body = body.child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(detail_heading("Result", rush))
                .child(render_markdown(
                    SharedString::from(format!("task-result-{}", task.id)),
                    result,
                    *rush,
                    md_style,
                )),
        );
    }

    div()
        .id("tasks-detail-column")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scrollbar()
        .p(padding)
        .child(body)
        .into_any_element()
}

struct NewTaskDialog {
    title: Entity<InputState>,
    scope: Entity<TextareaState>,
    criteria: Entity<TextareaState>,
    tags: Entity<InputState>,
    resources: Entity<InputState>,
    saving: bool,
    error: Option<String>,
}

fn open_new_task_dialog(app_state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    let title = cx.new(|cx| InputState::new(window, cx).placeholder("Short task title"));
    let scope = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder("Full context, goal, relevant files, and constraints")
            .rows(4)
    });
    let criteria = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder("How to verify the task is complete")
            .rows(2)
    });
    let tags = cx.new(|cx| InputState::new(window, cx).placeholder("rust, backend (optional)"));
    let resources =
        cx.new(|cx| InputState::new(window, cx).placeholder("crates/server/src/http/ (optional)"));
    let state = cx.new(|_| NewTaskDialog {
        title,
        scope,
        criteria,
        tags,
        resources,
        saving: false,
        error: None,
    });

    window.open_dialog(cx, move |dialog, _, cx| {
        let rush = *cx.rush_theme();
        let data = state.read(cx);
        let saving = data.saving;
        let err = data.error.clone();
        let form = v_flex()
            .w_full()
            .gap_3()
            .child(form_field(
                "Title",
                field_control(Input::new(&data.title), &rush).disabled(saving),
                &rush,
            ))
            .child(form_field("Scope", field_area(&data.scope, &rush), &rush))
            .child(form_field(
                "Acceptance criteria (optional)",
                field_area(&data.criteria, &rush),
                &rush,
            ))
            .child(form_field(
                "Specialty tags (optional)",
                field_control(Input::new(&data.tags), &rush).disabled(saving),
                &rush,
            ))
            .child(form_field(
                "Locked resources (optional)",
                field_control(Input::new(&data.resources), &rush).disabled(saving),
                &rush,
            ))
            .when_some(err, |col, msg| col.child(error_line(&msg, &rush)));

        let save_state = state.clone();
        let save_app = app_state.clone();
        dialog_frame(
            crate::theme::titled(dialog, dialog_title("New Task")),
            DialogWidth::Medium,
            cx,
        )
        .child(form)
        .footer(
            dialog_footer()
                .child(
                    cancel_button("new-task-cancel")
                        .disabled(saving)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    primary_button("new-task-submit")
                        .label("Create Task")
                        .loading(saving)
                        .disabled(saving)
                        .on_click(move |_, window, cx| {
                            submit_new_task(save_state.clone(), save_app.clone(), window, cx);
                        }),
                ),
        )
    });
}

fn submit_new_task(
    dialog_state: Entity<NewTaskDialog>,
    app_state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, scope, criteria, tags, resources) = {
        let d = dialog_state.read(cx);
        (
            d.title.read(cx).value().trim().to_owned(),
            d.scope.read(cx).value().trim().to_owned(),
            d.criteria.read(cx).value().trim().to_owned(),
            split_csv(d.tags.read(cx).value().as_ref()),
            split_csv(d.resources.read(cx).value().as_ref()),
        )
    };
    if title.is_empty() {
        dialog_state.update(cx, |d, cx| {
            d.error = Some("Enter a task title.".into());
            cx.notify();
        });
        return;
    }
    if scope.is_empty() {
        dialog_state.update(cx, |d, cx| {
            d.error = Some("Describe the task scope so a peer can pick it up.".into());
            cx.notify();
        });
        return;
    }
    let Some(api) = app_state.read(cx).api.clone() else {
        dialog_state.update(cx, |d, cx| {
            d.error = Some("Not connected to a server.".into());
            cx.notify();
        });
        return;
    };
    dialog_state.update(cx, |d, cx| {
        d.saving = true;
        d.error = None;
        cx.notify();
    });
    let payload = json!({
        "title": title,
        "scope": scope,
        "acceptanceCriteria": criteria,
        "tags": tags,
        "resources": resources,
    });
    let runtime = app_state.read(cx).runtime().handle().clone();
    let window_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let res = runtime
            .spawn(async move {
                api.post_json::<serde_json::Value>("/api/tasks", Some(&payload))
                    .await
            })
            .await;
        cx.update(|cx| match res {
            Ok(Ok(_)) => {
                app_state.update(cx, |s, cx| s.poll_tasks(cx));
                let _ = window_handle.update(cx, |_, window, cx| window.close_dialog(cx));
            }
            Ok(Err(err)) => {
                dialog_state.update(cx, |d, cx| {
                    d.saving = false;
                    d.error = Some(err.message);
                    cx.notify();
                });
            }
            Err(_) => {
                dialog_state.update(cx, |d, cx| {
                    d.saving = false;
                    d.error = Some("Could not create the task.".into());
                    cx.notify();
                });
            }
        });
    })
    .detach();
}
