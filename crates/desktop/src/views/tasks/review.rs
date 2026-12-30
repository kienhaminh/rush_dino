//! The checklist and draft belong to the exact submission being inspected.
use crate::{
    state::AppState,
    theme::{self, ActiveRushTheme as _, TYPE_BODY, TypeScale as _},
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, prelude::FluentBuilder as _,
};
use gpui_component::{Disableable as _, h_flex, input::TextareaState, v_flex};

struct ReviewForm {
    app: Entity<AppState>,
    generation: u64,
    id: String,
    revision: i64,
    checks: Vec<(String, bool)>,
    feedback: Entity<TextareaState>,
    editing: bool,
    saving: bool,
    error: Option<String>,
}

pub(super) fn criteria(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|line| {
            let item = line.strip_prefix("- ").unwrap_or(line);
            item.strip_prefix("[ ] ").unwrap_or(item)
        })
}

pub(super) fn form(
    app: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let state = app.read(cx);
    let task = state
        .task_feed()
        .selected_task()
        .filter(|task| task.user_review() && task.detailed && task.result.is_some())?;
    let generation = state.connection_generation;
    let id = task.task_id.clone();
    let revision = task.revision;
    let brief = task
        .acceptance
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&task.goal)
        .to_owned();
    let key = format!("review-{generation}-{id}-{revision}");
    Some(
        window
            .use_keyed_state(key, cx, |window, cx| ReviewForm {
                app: app.clone(),
                generation,
                id,
                revision,
                checks: criteria(&brief)
                    .map(|line| (line.to_owned(), false))
                    .collect(),
                feedback: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 6)
                        .placeholder("What should change?")
                }),
                editing: false,
                saving: false,
                error: None,
            })
            .into_any_element(),
    )
}

impl ReviewForm {
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving || (!self.editing && self.checks.iter().any(|(_, ok)| !*ok)) {
            return;
        }
        let text = self.feedback.read(cx).value().trim().to_owned();
        if self.editing && text.is_empty() {
            self.error = Some("Describe the changes you need.".into());
            cx.notify();
            return;
        }
        let state = self.app.read(cx);
        let generation = self.generation;
        if state.connection_generation != generation
            || !state.task_feed().selected_task().is_some_and(|t| {
                t.task_id == self.id && t.revision == self.revision && t.user_review()
            })
        {
            self.error = Some("This submission changed. Reopen the task.".into());
            cx.notify();
            return;
        }
        let Some(api) = state.api.clone() else {
            self.error = Some("Reconnect to review this task.".into());
            cx.notify();
            return;
        };
        let path = format!(
            "/api/tasks/{}/review",
            crate::client::ApiClient::path_segment(&self.id)
        );
        let mut body = serde_json::json!({"revision":self.revision,"decision":if self.editing {"request_changes"}else{"accept"}});
        if self.editing {
            body["feedback"] = text.into();
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let editor = cx.weak_entity();
        self.app.update(cx, |app, cx| {
            app.spawn_tokio(
                cx,
                async move { api.post_json::<serde_json::Value>(&path, Some(&body)).await },
                move |app, response, cx| {
                    if app.connection_generation != generation {
                        return;
                    }
                    if let Err(error) = response {
                        let _ = editor.update(cx, |form, cx| {
                            form.error = Some(error.message);
                            form.saving = false;
                            cx.notify();
                        });
                    } else {
                        for feed in [&mut app.task_inbox, &mut app.board] {
                            feed.review_epoch += 1;
                            if let Some(tasks) = &mut feed.tasks {
                                for task in tasks {
                                    task.detailed = false;
                                }
                            }
                        }
                    }
                    app.refresh_tasks(cx);
                },
            );
        });
    }
}

impl Render for ReviewForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let blocked = self.checks.iter().any(|(_, ok)| !*ok);
        v_flex()
            .w_full()
            .gap_3()
            .when(!self.checks.is_empty(), |col| {
                col.child(theme::detail_heading("Completion Criteria", &rush))
            })
            .children(self.checks.iter().enumerate().map(|(i, (text, ok))| {
                theme::checkbox(("review-check", i))
                    .checked(*ok)
                    .disabled(self.saving)
                    .accessibility_label(text.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .type_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(text.clone()),
                    )
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        this.checks[i].1 = *checked;
                        cx.notify();
                    }))
            }))
            .when(self.editing, |col| {
                col.child(theme::field_area(&self.feedback, &rush))
            })
            .when_some(self.error.as_ref(), |col, error| {
                col.child(theme::error_line(error, &rush))
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        theme::secondary_button("review-edit")
                            .label(if self.editing {
                                "Cancel"
                            } else {
                                "Request Changes"
                            })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.editing = !this.editing;
                                this.error = None;
                                if this.editing {
                                    this.feedback
                                        .update(cx, |input, cx| input.focus(window, cx));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::primary_button("review-send")
                            .label(if self.saving {
                                "Saving…"
                            } else if self.editing {
                                "Send Feedback"
                            } else {
                                "Accept"
                            })
                            .disabled(self.saving || (!self.editing && blocked))
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
