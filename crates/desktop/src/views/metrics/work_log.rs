//! Read the selected bot's task history on demand. Each request opens its original trace.
use super::*;
use crate::views::chat::dev::{model::local_time, open_trace};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trace {
    trace_id: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    title: String,
    started_at: String,
    duration_ms: Option<f64>,
    status: String,
    total_tokens: Option<f64>,
    cost_usd: Option<f64>,
    traces: Vec<Trace>,
    #[serde(default)]
    feedback: Option<String>,
    #[serde(default)]
    signals: Vec<String>,
}

#[derive(Default)]
pub(super) struct Log {
    pub(super) agent: Option<String>,
    tasks: model::Slot<Vec<Task>>,
    expanded: Option<String>,
}

impl Log {
    pub(super) fn reset(&mut self) {
        // A read from the previous server can still return after a reconnect.
        let generation = self.tasks.generation + 1;
        *self = Self::default();
        self.tasks.generation = generation;
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn apply_snapshot(&mut self, fixture: &serde_json::Value) {
        self.agent = fixture["taskBot"].as_str().map(str::to_owned);
        self.expanded = fixture["expandedTrace"].as_str().map(str::to_owned);
        self.tasks.data = serde_json::from_value(fixture["tasks"].clone()).ok();
    }
}

fn elapsed(ms: Option<f64>) -> String {
    match ms {
        Some(ms) if ms >= 3_600_000. => {
            format!("{}h {}m", ms as u64 / 3_600_000, ms as u64 / 60_000 % 60)
        }
        Some(ms) if ms >= 60_000. => format!("{}m {}s", ms as u64 / 60_000, ms as u64 / 1000 % 60),
        _ => duration(ms),
    }
}

fn summary(tasks: &[Task]) -> String {
    let finished: Vec<_> = tasks
        .iter()
        .filter(|t| matches!(t.status.as_str(), "completed" | "failed" | "aborted"))
        .collect();
    let done = finished.iter().filter(|t| t.status == "completed").count();
    if finished.is_empty() {
        return "No finished tasks yet".to_owned();
    }
    let mut text = format!("Completed {done} of {} tasks", finished.len());
    if let Some(tokens) = finished.iter().map(|t| t.total_tokens).sum::<Option<f64>>() {
        text.push_str(&format!(
            " · {} tokens / task",
            compact(Some(tokens / finished.len() as f64))
        ));
    }
    text
}

impl MetricsPanel {
    pub(super) fn show_tasks(&mut self, id: String, cx: &mut Context<Self>) {
        let offset = tz_offset_minutes(chrono::Local::now().offset().local_minus_utc());
        let path = format!(
            "/api/metrics/tasks?range={}&tzOffsetMinutes={offset}&agentId={}",
            self.range.as_str(),
            crate::client::ApiClient::path_segment(&id)
        );
        if self.log.tasks.key != path {
            self.log.reset();
        }
        self.log.agent = Some(id);
        self.fetch(
            path.clone(),
            true,
            |p| &mut p.log.tasks,
            cx,
            move |api| async move { api.get(&path).await.map_err(|e| e.message) },
        );
        cx.notify();
    }

    pub(super) fn task_history(&self, rush: &RushTheme, cx: &Context<Self>) -> AnyElement {
        let id = self.log.agent.as_deref().unwrap_or_default();
        let agents = &self.app_state.read(cx).agents;
        let log = &self.log.tasks;
        let mut page = v_flex().w_full().gap_3().child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    crate::theme::action_icon("usage-back", KitIcon::ArrowLeft, "All bots")
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.log.reset();
                            cx.notify();
                        })),
                )
                .child(render_bot_avatar(
                    agents.iter().find(|a| a.id == id),
                    id,
                    24.,
                    cx,
                ))
                .child(heading(
                    format!("{} · Recent tasks", agent_display_name(id, agents)),
                    rush,
                )),
        );
        if log.error.is_some() {
            page = page.child(muted("Could not load tasks. Refresh to try again.", rush));
        }
        let Some(tasks) = log.data.as_deref() else {
            return page
                .when(log.loading, |p| p.child(muted("Loading tasks…", rush)))
                .into_any_element();
        };
        if tasks.is_empty() {
            return page
                .child(muted("No request traces available in this range.", rush))
                .into_any_element();
        }
        page.child(muted(summary(tasks), rush))
            .child(v_flex().children(tasks.iter().enumerate().map(|(i, task)| {
                let key = task.traces.first().map(|t| t.trace_id.clone());
                let expanded = key.is_some() && self.log.expanded == key;
                let details = format!(
                    "{} · {} · {}",
                    local_time(&task.started_at),
                    label(&task.status),
                    elapsed(task.duration_ms)
                );
                let title = task.title.clone();
                let count = task.traces.len();
                v_flex()
                    .border_t_1()
                    .border_color(rush.hair)
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("usage-task-{i}")))
                            .py_2()
                            .gap_3()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(rush.item))
                            .tooltip(move |window, cx| {
                                Tooltip::new(title.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                panel.log.expanded = if expanded { None } else { key.clone() };
                                cx.notify();
                            }))
                            .child(
                                gpui_component::Icon::new(if expanded {
                                    KitIcon::ChevronDown
                                } else {
                                    KitIcon::ChevronRight
                                })
                                .size(px(14.))
                                .text_color(rush.icon),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_BODY)
                                            .text_color(rush.text)
                                            .child(task.title.clone()),
                                    )
                                    .child(muted(details, rush)),
                            )
                            .child(
                                v_flex()
                                    .items_end()
                                    .gap_1()
                                    .child(div().text_size(TYPE_BODY).text_color(rush.text).child(
                                        format!(
                                            "{} tokens · {}",
                                            compact(task.total_tokens),
                                            task.cost_usd.map_or_else(
                                                || "Price unavailable".to_owned(),
                                                |v| money(Some(v))
                                            )
                                        ),
                                    ))
                                    .child(muted(
                                        if count == 1 {
                                            "1 request".to_owned()
                                        } else {
                                            format!("{count} requests")
                                        },
                                        rush,
                                    )),
                            ),
                    )
                    .when(expanded, |block| {
                        block
                            .child(muted(
                                format!(
                                    "Feedback · {}   /   Signals · {}",
                                    task.feedback
                                        .as_deref()
                                        .map(label)
                                        .unwrap_or_else(|| "Unknown".to_owned()),
                                    if task.signals.is_empty() {
                                        "None recorded".to_owned()
                                    } else {
                                        task.signals
                                            .iter()
                                            .map(|s| label(s))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    }
                                ),
                                rush,
                            ))
                            .children(task.traces.iter().enumerate().map(|(j, trace)| {
                                let app = self.app_state.clone();
                                let trace_id = trace.trace_id.clone();
                                h_flex()
                                    .items_center()
                                    .pl_6()
                                    .py_1()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text)
                                            .child(trace.title.clone()),
                                    )
                                    .child(
                                        crate::theme::ghost_button(SharedString::from(format!(
                                            "task-trace-{i}-{j}"
                                        )))
                                        .label("Open trace")
                                        .on_click(
                                            move |_, window, cx| {
                                                open_trace(
                                                    app.clone(),
                                                    trace_id.clone(),
                                                    window,
                                                    cx,
                                                )
                                            },
                                        ),
                                    )
                            }))
                    })
            })))
            .when(tasks.len() == 50, |page| {
                page.child(muted("Showing the latest 50 tasks.", rush))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(status: &str, tokens: Option<f64>) -> Task {
        Task {
            title: String::new(),
            started_at: String::new(),
            duration_ms: None,
            status: status.into(),
            total_tokens: tokens,
            cost_usd: None,
            traces: Vec::new(),
            feedback: None,
            signals: Vec::new(),
        }
    }

    #[test]
    fn finished_task_average_includes_failed_work_but_not_in_flight_usage() {
        let mut tasks = vec![
            task("completed", Some(120.)),
            task("failed", Some(40.)),
            task("running", Some(500.)),
        ];
        assert_eq!(summary(&tasks), "Completed 1 of 2 tasks · 80 tokens / task");
        tasks.push(task("aborted", None));
        assert_eq!(summary(&tasks), "Completed 1 of 3 tasks");
    }
}
