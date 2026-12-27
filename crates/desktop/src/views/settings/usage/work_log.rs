//! Read the selected bot's task history on demand. Each request opens its original trace.
use super::*;
use crate::theme::TypeScale as _;
use crate::views::chat::trace::{model::local_time, open_trace};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trace {
    trace_id: String,
    title: String,
    #[serde(default)]
    channel: Option<Channel>,
}

#[derive(Deserialize)]
struct Channel {
    platform: String,
    title: Option<String>,
    outcome: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    title: String,
    #[serde(default)]
    channel: Option<Channel>,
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

// Older servers can return an internal prompt instead of a message excerpt. Do not
// expose its wrapper or infer a message from the instructions that follow it.
fn display_title(title: &str) -> &str {
    if title.trim_start().starts_with("[Started by agent channel") {
        "Channel message"
    } else {
        title
    }
}

fn channel_label(channel: Option<&Channel>) -> Option<String> {
    let channel = channel?;
    let platform = match channel.platform.as_str() {
        "telegram" => "Telegram",
        _ => return None,
    };
    let mut text = platform.to_owned();
    if let Some(title) = channel
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        text.push_str(", ");
        text.push_str(title);
    }
    if let Some(outcome) = match channel.outcome.as_deref() {
        Some("replied") => Some("Replied"),
        Some("reacted") => Some("Reacted"),
        Some("no_reply") => Some("No reply"),
        Some("replied_and_reacted") => Some("Replied and reacted"),
        Some("delivery_failed") => Some("Delivery failed"),
        _ => None,
    } {
        text.push_str(", ");
        text.push_str(outcome);
    }
    Some(text)
}

fn request_title(title: &str, channel: Option<&Channel>) -> String {
    let title = display_title(title);
    channel_label(channel).map_or_else(|| title.to_owned(), |label| format!("{label} — {title}"))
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
            ", {} tokens per task",
            compact(Some(tokens / finished.len() as f64))
        ));
    }
    text
}

impl UsagePanel {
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
                .child(crate::theme::toolbar_group(
                    [
                        crate::theme::action_icon("usage-back", KitIcon::ArrowLeft, "All bots")
                            .on_click(cx.listener(|panel, _, _, cx| {
                                panel.log.reset();
                                cx.notify();
                            })),
                    ],
                    rush,
                ))
                .child(render_bot_avatar(
                    agents.iter().find(|a| a.id == id),
                    id,
                    24.,
                    cx,
                ))
                .child(heading(
                    format!("{} — Recent tasks", agent_display_name(id, agents)),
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
                let channel_source = task.channel.as_ref().and_then(|c| {
                    let platform = match c.platform.as_str() {
                        "telegram" => "Telegram",
                        _ => return None,
                    };
                    let title = c.title.as_deref().map(str::trim).filter(|s| !s.is_empty());
                    Some(match title {
                        Some(t) => format!("{platform}: {t}"),
                        None => platform.to_owned(),
                    })
                });
                let channel_outcome = task.channel.as_ref().and_then(|c| {
                    let (label, tone) = match c.outcome.as_deref() {
                        Some("replied") => ("Replied", crate::theme::TagTone::Success),
                        Some("reacted") => ("Reacted", crate::theme::TagTone::Neutral),
                        Some("no_reply") => ("No reply", crate::theme::TagTone::Neutral),
                        Some("replied_and_reacted") => {
                            ("Replied and reacted", crate::theme::TagTone::Success)
                        }
                        Some("delivery_failed") => {
                            ("Delivery failed", crate::theme::TagTone::Attention)
                        }
                        _ => return None,
                    };
                    Some((label, tone))
                });
                let mut meta_items = Vec::new();
                if let Some(src) = channel_source {
                    meta_items.push(src);
                }
                meta_items.push(local_time(&task.started_at));
                meta_items.push(label(&task.status));
                meta_items.push(elapsed(task.duration_ms));
                let details = crate::theme::meta_row(meta_items, rush);
                let title = display_title(&task.title).to_owned();
                let channel = channel_label(task.channel.as_ref());
                let tooltip = channel
                    .as_ref()
                    .map_or_else(|| title.clone(), |channel| format!("{channel} — {title}"));
                let count = task.traces.len();
                let price_text = task
                    .cost_usd
                    .map_or_else(|| "Price unavailable".to_owned(), |v| money(Some(v)));
                let requests_text = if count == 1 {
                    "1 request".to_owned()
                } else {
                    format!("{count} requests")
                };
                v_flex()
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("usage-task-{i}")))
                            .px_2()
                            .py_2()
                            .rounded(crate::theme::RADIUS_SM)
                            .gap_3()
                            .items_center()
                            .cursor_pointer()
                            .smooth()
                            .hover_bg(rush.item)
                            .active_bg(rush.selection)
                            .tooltip(move |window, cx| {
                                Tooltip::new(tooltip.clone()).build(window, cx)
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
                                .size(crate::theme::ICON_MD)
                                .text_color(rush.icon),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .type_size(TYPE_BODY)
                                                    .text_color(rush.text)
                                                    .child(title),
                                            )
                                            .when_some(channel_outcome, |row, (text, tone)| {
                                                row.child(crate::theme::tag(text, tone, rush))
                                            }),
                                    )
                                    .when_some(details, |column, meta| column.child(meta)),
                            )
                            .child(
                                v_flex()
                                    .items_end()
                                    .gap_1()
                                    .child(
                                        div().type_size(TYPE_BODY).text_color(rush.text).child(
                                            format!("{} tokens", compact(task.total_tokens)),
                                        ),
                                    )
                                    .when_some(
                                        crate::theme::meta_row([price_text, requests_text], rush),
                                        |col, meta| col.child(meta),
                                    ),
                            ),
                    )
                    .when(expanded, |block| {
                        block
                            .when_some(
                                crate::theme::meta_row(
                                    [
                                        format!(
                                            "Feedback: {}",
                                            task.feedback
                                                .as_deref()
                                                .map(label)
                                                .unwrap_or_else(|| "Unknown".to_owned())
                                        ),
                                        format!(
                                            "Signals: {}",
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
                                    ],
                                    rush,
                                ),
                                |el, meta| el.child(meta),
                            )
                            .children(task.traces.iter().enumerate().map(|(j, trace)| {
                                let app = self.app_state.clone();
                                let trace_id = trace.trace_id.clone();
                                let title = request_title(&trace.title, trace.channel.as_ref());
                                let tooltip = title.clone();
                                h_flex()
                                    .items_center()
                                    .pl_6()
                                    .py_1()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "task-trace-title-{i}-{j}"
                                            )))
                                            .flex_1()
                                            .min_w_0()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tooltip.clone()).build(window, cx)
                                            })
                                            .truncate()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text)
                                            .child(title),
                                    )
                                    .child(
                                        crate::theme::ghost_button(SharedString::from(format!(
                                            "task-trace-{i}-{j}"
                                        )))
                                        .label("Open Trace")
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
            channel: None,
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
    fn channel_titles_and_legacy_prompts_are_safe() {
        let channel = Channel {
            platform: "telegram".into(),
            title: Some("Release chat".into()),
            outcome: Some("no_reply".into()),
        };
        assert_eq!(
            request_title("Can you check this?", Some(&channel)),
            "Telegram, Release chat, No reply — Can you check this?"
        );
        assert_eq!(
            request_title(
                "[Started by agent channel:secret, not the user] instructions",
                None
            ),
            "Channel message"
        );
        assert_eq!(
            request_title("[Started by agent channel:abc", Some(&channel)),
            "Telegram, Release chat, No reply — Channel message"
        );
        assert_eq!(request_title("Regular request", None), "Regular request");
        let unknown = Channel {
            platform: "telegram".into(),
            title: None,
            outcome: Some("new_status".into()),
        };
        assert_eq!(channel_label(Some(&unknown)).as_deref(), Some("Telegram"));
    }

    #[test]
    fn finished_task_average_includes_failed_work_but_not_in_flight_usage() {
        let mut tasks = vec![
            task("completed", Some(120.)),
            task("failed", Some(40.)),
            task("running", Some(500.)),
        ];
        assert_eq!(
            summary(&tasks),
            "Completed 1 of 2 tasks, 80 tokens per task"
        );
        tasks.push(task("aborted", None));
        assert_eq!(summary(&tasks), "Completed 1 of 3 tasks");
    }
}
