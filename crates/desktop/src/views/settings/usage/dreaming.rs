//! Dreaming usage and measured outcomes.
use super::*;
use crate::theme::TypeScale as _;
use crate::views::chat::trace::{model::local_time, open_trace};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    summary: Summary,
    issues: Vec<Issue>,
    runs: Vec<Run>,
    detectors: Vec<Detector>,
    #[serde(default)]
    learning: Learning,
    #[serde(default)]
    proposals: Vec<Proposal>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Learning {
    confirmed: i64,
    estimated_savings_usd: Option<f64>,
    net_savings_usd: Option<f64>,
    calibration: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Proposal {
    id: String,
    kind: String,
    subject: String,
    status: String,
    created_at: String,
    reason: Option<String>,
    cost_usd: Option<f64>,
    tokens: Option<f64>,
    observed_tasks: i64,
    savings_usd: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposalDetail {
    proposal: Proposal,
    before: Option<String>,
    after: Option<String>,
    diff: Option<String>,
    evidence_ids: Vec<String>,
    events: Vec<ProposalEvent>,
    redacted: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposalEvent {
    dream_id: Option<String>,
    status: String,
    reason: Option<String>,
    created_at: String,
    data: serde_json::Value,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    cycles: i64,
    tokens: i64,
    cost_usd: Option<f64>,
    improved: i64,
    measuring: i64,
    reopened: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sample {
    tasks: i64,
    tokens: Option<f64>,
    cost_usd: Option<f64>,
    correction_rate: Option<f64>,
    #[serde(default)]
    feedback_tasks: i64,
    signal_rate: Option<f64>,
    duration_ms: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    id: String,
    agent_id: String,
    detector: String,
    priority: i64,
    status: String,
    tasks: i64,
    occurrences: i64,
    finding: Option<String>,
    action: Option<String>,
    #[serde(default)]
    checks: Vec<String>,
    trace_ids: Vec<String>,
    cost_usd: Option<f64>,
    before: Sample,
    after: Sample,
    savings_usd: Option<f64>,
    break_even_tasks: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: String,
    started_at: String,
    duration_ms: Option<f64>,
    status: String,
    tokens: i64,
    trace_id: Option<String>,
    cost_usd: Option<f64>,
    stages: Vec<Stage>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stage {
    stage: String,
    issue_id: Option<String>,
    model: String,
    calls: i64,
    tokens: Option<f64>,
    prompt_tokens: Option<f64>,
    cache_read_tokens: Option<f64>,
    cache_write_tokens: Option<f64>,
    cost_usd: Option<f64>,
}
#[derive(Deserialize)]
struct Detector {
    detector: String,
    reviewed: i64,
    dismissed: i64,
}
#[derive(Default)]
pub(super) struct DreamState {
    data: model::Slot<Report>,
    issue: Option<String>,
    run: Option<String>,
    proposal: Option<String>,
    full_versions: bool,
    proposal_detail: model::Slot<ProposalDetail>,
}
impl DreamState {
    pub(super) fn mark_stale(&mut self) {
        self.data.stale = true;
        self.proposal_detail.stale = true;
        self.proposal_detail.generation += 1;
        self.proposal_detail.data = None;
        self.proposal_detail.loading = false;
    }
    pub(super) fn reset(&mut self) {
        let generation = self.data.generation + 1;
        let detail_generation = self.proposal_detail.generation + 1;
        *self = Self::default();
        self.data.generation = generation;
        self.proposal_detail.generation = detail_generation;
    }
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn apply_snapshot(&mut self, f: &serde_json::Value) {
        self.issue = f["expandedIssue"].as_str().map(str::to_owned);
        self.run = f["expandedDream"].as_str().map(str::to_owned);
        self.proposal = f["expandedProposal"].as_str().map(str::to_owned);
        self.proposal_detail.data = serde_json::from_value(f["proposalDetail"].clone()).ok();
        self.data.data = serde_json::from_value(f["dreaming"].clone()).ok();
    }
}
fn price(v: Option<f64>) -> String {
    v.map_or_else(|| "Price unavailable".to_owned(), |v| money(Some(v)))
}
fn case_descriptions(data: &serde_json::Value) -> Vec<String> {
    let Some(cases) = data.get("cases").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    cases
        .iter()
        .filter_map(|case| {
            if let Some(text) = case.as_str() {
                return Some(text.to_owned());
            }
            let mut parts = [
                "name", "input", "expected", "actual", "passed", "status", "reason",
            ]
            .iter()
            .filter_map(|key| {
                let value = case.get(*key)?;
                let value = value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_bool().map(|v| v.to_string()))?;
                Some(format!("{}: {value}", label(key)))
            })
            .collect::<Vec<_>>();
            if let Some(id) = case.get("id").and_then(serde_json::Value::as_str)
                && matches!(id, "missing_context" | "changed_file" | "current_context")
            {
                parts.insert(0, label(id));
            }
            for (key, title) in [("baseline", "Baseline"), ("candidate", "Candidate")] {
                if let Some(result) = case.get(key) {
                    let status = result.get("status").and_then(serde_json::Value::as_str);
                    let reason = result.get("reason").and_then(serde_json::Value::as_str);
                    if let Some(status) = status {
                        let mut text = format!("{title} {}", label(status));
                        if let Some(reason) = reason {
                            text.push_str(&format!(" ({reason})"));
                        }
                        parts.push(text);
                    }
                }
            }
            (!parts.is_empty()).then(|| parts.join(", "))
        })
        .collect()
}
fn plural_count(count: i64, one: &str, many: &str) -> String {
    let unit = if count == 1 { one } else { many };
    format!("{count} {unit}")
}
fn dream_status_tone(status: &str) -> crate::theme::DotTone {
    match status {
        "confirmed" | "improved" | "applied" | "completed" | "passed" => crate::theme::DotTone::Ok,
        "running" | "active" => crate::theme::DotTone::Live,
        "watching" | "measuring" | "proposed" | "staged" | "pending" => {
            crate::theme::DotTone::Attention
        }
        "reopened" | "failed" | "reverted" | "rejected" | "dismissed" => crate::theme::DotTone::Bad,
        _ => crate::theme::DotTone::Idle,
    }
}
fn sample(s: &Sample, detector: &str) -> String {
    let mut parts = vec![
        plural_count(s.tasks, "task", "tasks"),
        format!("{} tokens", compact(s.tokens)),
        price(s.cost_usd),
        duration(s.duration_ms),
    ];
    if detector != "correction" {
        parts.push(format!("signals {}", percent(s.signal_rate)));
    }
    if s.feedback_tasks > 0 {
        parts.push(format!(
            "corrections {} ({})",
            percent(s.correction_rate),
            plural_count(s.feedback_tasks, "reply", "replies")
        ));
    } else if detector == "correction" {
        parts.push("no feedback".to_owned());
    }
    parts.join(", ")
}
impl UsagePanel {
    fn load_proposal(&mut self, id: &str, cx: &mut Context<Self>) {
        let escaped = id
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect::<String>();
        let path = format!("/api/metrics/dreaming/proposals/{escaped}");
        self.fetch(
            path.clone(),
            true,
            |p| &mut p.dream.proposal_detail,
            cx,
            move |api| async move { api.get(&path).await.map_err(|e| e.message) },
        );
    }
    pub(super) fn load_dream(&mut self, force: bool, cx: &mut Context<Self>) {
        if (self.dream.proposal_detail.stale || force)
            && let Some(id) = self.dream.proposal.clone()
        {
            self.load_proposal(&id, cx);
        }
        let offset = tz_offset_minutes(chrono::Local::now().offset().local_minus_utc());
        let path = format!(
            "/api/metrics/dreaming?range={}&tzOffsetMinutes={offset}",
            self.range.as_str()
        );
        self.fetch(
            path.clone(),
            force,
            |p| &mut p.dream.data,
            cx,
            move |api| async move { api.get(&path).await.map_err(|e| e.message) },
        );
    }
    pub(super) fn dream_view(&self, rush: &RushTheme, cx: &Context<Self>) -> AnyElement {
        let slot = &self.dream.data;
        let mut page = v_flex().w_full().gap_4();
        if let Some(err) = &slot.error {
            page = page.child(crate::theme::section_error(
                &format!(
                    "Couldn't load Dreaming. {}",
                    crate::theme::plain_reason(err)
                ),
                crate::theme::retry_button("dream-retry")
                    .disabled(slot.loading)
                    .on_click(cx.listener(|p, _, _, cx| p.load_dream(true, cx))),
                rush,
            ));
        }
        let Some(data) = &slot.data else {
            return if slot.loading {
                page.child(crate::theme::loading_line("Loading Dreaming…", rush))
            } else if slot.error.is_none() {
                page.child(crate::theme::notice("No Dreaming data yet", "", None, rush).py_8())
            } else {
                page
            }
            .into_any_element();
        };
        let s = &data.summary;
        let figure = |name, value, detail| {
            kpi_card(
                &Kpi {
                    name,
                    value,
                    detail: Some(detail),
                    values: vec![],
                    index: 0,
                },
                rush,
            )
        };
        page = page.child(heading("Memory Maintenance", rush));
        if data.runs.is_empty() {
            page = page.child(muted("No cycles in this range.", rush));
        }
        for (i, run) in data.runs.iter().enumerate() {
            let id = run.id.clone();
            let expanded = self.dream.run.as_ref() == Some(&id);
            let mut meta_items = vec![local_time(&run.started_at), label(&run.status)];
            if let Some(ms) = run.duration_ms {
                meta_items.push(duration(Some(ms)));
            }
            meta_items.push(format!("{} tokens", compact(Some(run.tokens as f64))));
            meta_items.push(price(run.cost_usd));
            let mut row = v_flex().child(
                h_flex()
                    .id(SharedString::from(format!("dream-run-{i}")))
                    .px_2()
                    .py_2()
                    .rounded(crate::theme::RADIUS_SM)
                    .gap_3()
                    .items_center()
                    .cursor_pointer()
                    .smooth()
                    .hover_bg(rush.item)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.dream.run = if expanded { None } else { Some(id.clone()) };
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
                    .when_some(crate::theme::meta_row(meta_items, rush), |el, meta| {
                        el.child(meta)
                    }),
            );
            if expanded {
                for stage in &run.stages {
                    let hit = stage
                        .cache_read_tokens
                        .zip(stage.prompt_tokens)
                        .and_then(|(read, prompt)| (prompt > 0.).then_some(read / prompt));
                    let mut name = label(&stage.stage);
                    if let Some(issue) = data
                        .issues
                        .iter()
                        .find(|i| Some(&i.id) == stage.issue_id.as_ref())
                    {
                        name.push_str(&format!(": {}", label(&issue.detector)));
                    }
                    let usage = crate::theme::meta_row(
                        [
                            format!("{} tokens", compact(stage.tokens)),
                            format!("{} cached", percent(hit)),
                            plural_count(stage.calls, "call", "calls"),
                            price(stage.cost_usd),
                        ],
                        rush,
                    );
                    let cache = crate::theme::meta_row(
                        [
                            format!("{} input", compact(stage.prompt_tokens)),
                            format!("{} cache read", compact(stage.cache_read_tokens)),
                            format!("{} cache write", compact(stage.cache_write_tokens)),
                        ],
                        rush,
                    );
                    row = row.child(
                        v_flex()
                            .pl_6()
                            .gap_1()
                            .pb_2()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .type_size(TYPE_BODY)
                                            .text_color(rush.text)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child(stage.model.clone()),
                                    ),
                            )
                            .when_some(usage, |el, meta| el.child(meta))
                            .when_some(cache, |el, meta| el.child(meta)),
                    );
                }
                if let Some(trace) = &run.trace_id {
                    let app = self.app_state.clone();
                    let trace = trace.clone();
                    row = row.child(
                        h_flex().child(
                            crate::theme::ghost_button(SharedString::from(format!(
                                "dream-run-trace-{i}"
                            )))
                            .label("Open Trace")
                            .on_click(move |_, window, cx| {
                                open_trace(app.clone(), trace.clone(), window, cx)
                            }),
                        ),
                    );
                }
            }
            page = page.child(row);
        }
        // Keep historical research accessible without showing empty legacy metrics.
        if !data.proposals.is_empty() || !data.issues.is_empty() || !data.detectors.is_empty() {
            page = page
                .child(
                    h_flex()
                        .gap_4()
                        .items_start()
                        .child(figure(
                            "Dream cost",
                            money(s.cost_usd),
                            format!("{} cycles", s.cycles),
                        ))
                        .child(figure(
                            "Tokens",
                            compact(Some(s.tokens as f64)),
                            "Across all stages".to_owned(),
                        ))
                        .child(figure(
                            "Improved",
                            s.improved.to_string(),
                            format!("{} measuring, {} reopened", s.measuring, s.reopened),
                        )),
                )
                .child(heading("Past Research", rush));
            let learning = &data.learning;
            let mut learning_parts = vec![format!("{} confirmed", learning.confirmed)];
            if let Some(savings) = learning.estimated_savings_usd {
                learning_parts.push(format!("Estimated savings: {}", money(Some(savings))));
            }
            if let Some(net) = learning.net_savings_usd {
                learning_parts.push(format!("Net: {}", money(Some(net))));
            }
            if let Some(calibration) = &learning.calibration {
                learning_parts.push(format!("Calibration: {calibration}"));
            }
            if let Some(meta) = crate::theme::meta_row(learning_parts, rush) {
                page = page.child(meta);
            }
            if data.proposals.is_empty() {
                page = page.child(muted("No research proposals in this range.", rush));
            }
            for (i, proposal) in data.proposals.iter().enumerate() {
                let id = proposal.id.clone();
                let expanded = self.dream.proposal.as_ref() == Some(&id);
                let mut row = v_flex().child(
                    h_flex()
                        .id(SharedString::from(format!("dream-proposal-{i}")))
                        .px_2()
                        .py_2()
                        .rounded(crate::theme::RADIUS_SM)
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .smooth()
                        .hover_bg(rush.item)
                        .active_bg(rush.selection)
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.dream.full_versions = false;
                            p.dream.proposal = if expanded { None } else { Some(id.clone()) };
                            if !expanded {
                                p.dream.proposal_detail.generation += 1;
                                p.dream.proposal_detail.data = None;
                                p.dream.proposal_detail.error = None;
                                p.dream.proposal_detail.loading = false;
                                p.load_proposal(&id, cx);
                            }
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
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .type_size(TYPE_BODY)
                                                .text_color(rush.text)
                                                .child(proposal.subject.clone()),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(crate::theme::status_dot(
                                                    dream_status_tone(&proposal.status),
                                                    rush,
                                                ))
                                                .child(
                                                    div()
                                                        .type_size(TYPE_MICRO)
                                                        .text_color(rush.text_muted)
                                                        .child(label(&proposal.status)),
                                                ),
                                        ),
                                )
                                .when_some(
                                    crate::theme::meta_row(
                                        [label(&proposal.kind), local_time(&proposal.created_at)],
                                        rush,
                                    ),
                                    |el, meta| el.child(meta),
                                ),
                        ),
                );
                if expanded {
                    let slot = &self.dream.proposal_detail;
                    let mut details = v_flex().pl_6().pb_2().gap_2().min_w_0();
                    if let Some(reason) = &proposal.reason {
                        details =
                            details.child(crate::theme::kv_row("Outcome", reason.clone(), rush));
                    }
                    if slot.loading {
                        details = details.child(muted("Loading details…", rush));
                    }
                    if slot.error.is_some() {
                        details = details.child(muted(
                            "Could not load details. Close and reopen to retry.",
                            rush,
                        ));
                    }
                    if let Some(detail) = &slot.data {
                        let p = &detail.proposal;
                        if let Some(meta) = crate::theme::meta_row(
                            [
                                format!("{} tokens", compact(p.tokens)),
                                price(p.cost_usd),
                                format!(
                                    "{} observed",
                                    plural_count(p.observed_tasks, "task", "tasks")
                                ),
                            ],
                            rush,
                        ) {
                            details = details.child(meta);
                        }
                        if let Some(savings) = p.savings_usd {
                            details = details.child(crate::theme::kv_row(
                                "Estimated savings",
                                money(Some(savings)),
                                rush,
                            ));
                        }
                        if !detail.evidence_ids.is_empty() {
                            details = details.child(muted(
                                format!("{} evidence references", detail.evidence_ids.len()),
                                rush,
                            ));
                        }
                        if detail.redacted {
                            details = details.child(muted("Sensitive content was redacted.", rush));
                        }
                        let long = detail.diff.is_some()
                            && [&detail.before, &detail.after]
                                .iter()
                                .filter_map(|v| v.as_deref())
                                .any(|text| text.len() > 600 || text.lines().count() > 10);
                        if long {
                            let full = self.dream.full_versions;
                            details = details.child(
                                h_flex().child(
                                    crate::theme::ghost_button(SharedString::from(format!(
                                        "dream-versions-{i}"
                                    )))
                                    .label(if full {
                                        "Show Changes"
                                    } else {
                                        "Compare Full Versions"
                                    })
                                    .on_click(cx.listener(move |p, _, _, cx| {
                                        p.dream.full_versions = !full;
                                        cx.notify();
                                    })),
                                ),
                            );
                        }
                        let diff_only = long && !self.dream.full_versions;
                        for (title, content) in [
                            ("Before", &detail.before),
                            ("After", &detail.after),
                            ("Changes", &detail.diff),
                        ] {
                            if (title == "Changes") != diff_only {
                                continue;
                            }
                            if let Some(content) = content.as_ref().filter(|s| !s.is_empty()) {
                                details = details.child(
                                    div()
                                        .type_size(TYPE_BODY)
                                        .text_color(rush.text)
                                        .child(format!("{title}\n{content}")),
                                );
                            }
                        }
                        if !detail.redacted {
                            let trace = detail
                                .events
                                .iter()
                                .rev()
                                .filter_map(|e| e.dream_id.as_ref())
                                .find_map(|id| {
                                    data.runs.iter().find(|run| &run.id == id)?.trace_id.clone()
                                });
                            if let Some(trace) = trace {
                                let app = self.app_state.clone();
                                details =
                                    details.child(
                                        h_flex().child(
                                            crate::theme::ghost_button(SharedString::from(
                                                format!("dream-proposal-trace-{i}"),
                                            ))
                                            .label("Open Dream Trace")
                                            .on_click(move |_, window, cx| {
                                                open_trace(app.clone(), trace.clone(), window, cx)
                                            }),
                                        ),
                                    );
                            }
                        }
                        for event in &detail.events {
                            let mut text = format!(
                                "{}, {}",
                                local_time(&event.created_at),
                                label(&event.status)
                            );
                            if let Some(reason) = &event.reason {
                                text.push_str(&format!(": {reason}"));
                            }
                            details = details.child(muted(text, rush));
                            for case in case_descriptions(&event.data) {
                                details = details.child(muted(format!("Test: {case}"), rush));
                            }
                        }
                    }
                    row = row.child(details);
                }
                page = page.child(row);
            }
            page = page.child(heading("Priority Issues", rush));
            if data.issues.is_empty() {
                page = page.child(muted("No issues in this range.", rush));
            }
            for (i, issue) in data.issues.iter().enumerate() {
                let id = issue.id.clone();
                let expanded = self.dream.issue.as_ref() == Some(&id);
                let mut row = v_flex().child(
                    h_flex()
                        .id(SharedString::from(format!("dream-issue-{i}")))
                        .px_2()
                        .py_2()
                        .rounded(crate::theme::RADIUS_SM)
                        .gap_3()
                        .items_center()
                        .cursor_pointer()
                        .smooth()
                        .hover_bg(rush.item)
                        .active_bg(rush.selection)
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.dream.issue = if expanded { None } else { Some(id.clone()) };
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
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .type_size(TYPE_BODY)
                                                        .text_color(rush.text)
                                                        .child(label(&issue.detector)),
                                                )
                                                .child(crate::theme::tag(
                                                    format!("P{}", issue.priority),
                                                    crate::theme::TagTone::Neutral,
                                                    rush,
                                                )),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(crate::theme::status_dot(
                                                    dream_status_tone(&issue.status),
                                                    rush,
                                                ))
                                                .child(
                                                    div()
                                                        .type_size(TYPE_MICRO)
                                                        .text_color(rush.text_muted)
                                                        .child(label(&issue.status)),
                                                ),
                                        ),
                                )
                                .when_some(
                                    crate::theme::meta_row(
                                        [
                                            agent_display_name(
                                                &issue.agent_id,
                                                &self.app_state.read(cx).agents,
                                            )
                                            .to_owned(),
                                            plural_count(issue.tasks, "task", "tasks"),
                                            plural_count(
                                                issue.occurrences,
                                                "occurrence",
                                                "occurrences",
                                            ),
                                        ],
                                        rush,
                                    ),
                                    |el, meta| el.child(meta),
                                ),
                        ),
                );
                if expanded {
                    let mut details = v_flex().pl_6().pb_2().gap_2().min_w_0();
                    if let Some(finding) = &issue.finding {
                        details = details.child(
                            div()
                                .type_size(TYPE_BODY)
                                .text_color(rush.text)
                                .child(finding.clone()),
                        );
                    }
                    if let Some(action) = &issue.action {
                        details = details.child(crate::theme::kv_row(
                            "Suggested action",
                            action.clone(),
                            rush,
                        ));
                    }
                    if !issue.checks.is_empty() {
                        details = details.child(h_flex().flex_wrap().gap_1p5().children(
                            issue.checks.iter().map(|s| {
                                crate::theme::tag(label(s), crate::theme::TagTone::Neutral, rush)
                            }),
                        ));
                    }
                    if issue.before.tasks > 0 || issue.after.tasks > 0 {
                        details = details
                        .child(crate::theme::kv_row(
                            "Before",
                            sample(&issue.before, &issue.detector),
                            rush,
                        ))
                        .child(crate::theme::kv_row(
                            "After",
                            sample(&issue.after, &issue.detector),
                            rush,
                        ))
                        .child(muted(
                            "Averages per task, matched by bot, model and tools. Only explicit replies count as feedback.",
                            rush,
                        ));
                    } else if issue.status == "measuring" {
                        details = details.child(muted(
                            "Waiting for comparable tasks after the change.",
                            rush,
                        ));
                    }
                    if issue.cost_usd.is_some() || issue.savings_usd.is_some() {
                        let mut costs = vec![format!(
                            "Investigation and review: {}",
                            price(issue.cost_usd)
                        )];
                        if let Some(savings) = issue.savings_usd {
                            let direction = if savings < 0.0 { "more" } else { "less" };
                            costs.push(format!(
                                "{} {direction} per task",
                                money(Some(savings.abs()))
                            ));
                        }
                        if let Some(tasks) = issue.break_even_tasks {
                            let unit = if (tasks - 1.0).abs() < f64::EPSILON {
                                "task"
                            } else {
                                "tasks"
                            };
                            costs.push(format!(
                                "Estimated break-even in {} {unit}",
                                number(Some(tasks))
                            ));
                        }
                        if let Some(meta) = crate::theme::meta_row(costs, rush) {
                            details = details.child(meta);
                        }
                    }
                    row = row.child(details);
                    for (j, trace) in issue.trace_ids.iter().take(5).enumerate() {
                        let app = self.app_state.clone();
                        let trace = trace.clone();
                        row = row.child(
                            h_flex().child(
                                crate::theme::ghost_button(SharedString::from(format!(
                                    "dream-issue-trace-{i}-{j}"
                                )))
                                .label(format!("Open Request Trace {}", j + 1))
                                .on_click(
                                    move |_, window, cx| {
                                        open_trace(app.clone(), trace.clone(), window, cx)
                                    },
                                ),
                            ),
                        );
                    }
                }
                page = page.child(row);
            }
            page = page.child(heading("Detectors", rush));
            if data.detectors.is_empty() {
                page = page.child(muted("No detector reviews in this range.", rush));
            }
            for d in &data.detectors {
                if let Some(meta) = crate::theme::meta_row(
                    [
                        label(&d.detector),
                        format!("{} reviewed", d.reviewed),
                        format!("{} dismissed", d.dismissed),
                    ],
                    rush,
                ) {
                    page = page.child(meta);
                }
            }
        }
        page.into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_prices_and_sample_rates_remain_unknown() {
        let s: Sample = serde_json::from_str(r#"{"tasks":0,"tokens":null,"costUsd":null,"correctionRate":null,"signalRate":null,"durationMs":null}"#).unwrap();
        assert!(sample(&s, "repeated_read").contains("Price unavailable"));
        assert!(sample(&s, "correction").contains("no feedback"));
        assert!(!sample(&s, "correction").contains("signals"));
    }
    #[test]
    fn proposal_cases_show_readable_results_without_raw_json() {
        let data = serde_json::json!({"cases": [
            {"name":"unchanged", "baseline":{"status":"fail","reason":"repeated","transcript":"hidden"}, "candidate":{"status":"pass","reason":"reused"}},
            "fallback case", {"internalId":"hidden"}
        ]});
        let cases = case_descriptions(&data);
        assert_eq!(cases.len(), 2);
        assert!(cases[0].contains("unchanged"));
        assert!(cases[0].contains("Baseline Fail (repeated)"));
        assert!(cases[0].contains("Candidate Pass (reused)"));
        assert!(!cases[0].contains("hidden"));
        assert_eq!(cases[1], "fallback case");
    }
}
