//! Rules behind the Developer-mode chat views (web `MessageTrace`, `ContextWindow`,
//! `ContextDetails`, `HostActivity`): what to read, which span counts, and how values read.
//! A value the server did not send stays `None` and shows as unavailable, never as zero.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::models::ConversationMetrics;

pub const UNAVAILABLE: &str = "—";

// ---------- Trace routes and data ----------

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraceRoot {
    pub trace_id: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub failure_class: Option<String>,
    pub cost_micro_usd: Option<f64>,
    pub duration_ms: Option<f64>,
    pub started_at: String,
    pub span_count: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraceList {
    pub items: Vec<TraceRoot>,
    pub total: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Span {
    pub span_id: String,
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub conversation_id: Option<String>,
    pub agent_id: Option<String>,
    pub failure_class: Option<String>,
    pub attributes: Option<Value>,
    pub retention_pin: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub auth_method: Option<String>,
    pub prompt_tokens: Option<f64>,
    pub completion_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub cache_write_tokens: Option<f64>,
    pub cost_micro_usd: Option<f64>,
    pub duration_ms: Option<f64>,
    pub input_excerpt: Option<String>,
    pub output_excerpt: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

impl Span {
    pub fn is_failure(&self) -> bool {
        self.status == "error" || self.failure_class.is_some()
    }

    pub fn is_running(&self) -> bool {
        self.status == "running" || self.ended_at.is_none()
    }

    fn attr(&self, key: &str) -> Option<&Value> {
        self.attributes.as_ref()?.get(key)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraceDetail {
    pub trace_id: String,
    pub spans: Vec<Span>,
}

pub const PAGE: usize = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TraceScope {
    #[default]
    Conversation,
    All,
}

impl TraceScope {
    pub const ALL: [Self; 2] = [Self::Conversation, Self::All];
    pub fn label(self) -> &'static str {
        match self {
            Self::Conversation => "This conversation (desktop)",
            Self::All => "All traces",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    Any,
    Errors,
    Running,
    Ok,
}

impl StatusFilter {
    pub const ALL: [Self; 4] = [Self::Any, Self::Errors, Self::Running, Self::Ok];
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any status",
            Self::Errors => "Errors",
            Self::Running => "Running",
            Self::Ok => "OK",
        }
    }
    fn value(self) -> Option<&'static str> {
        match self {
            Self::Any => None,
            Self::Errors => Some("error"),
            Self::Running => Some("running"),
            Self::Ok => Some("ok"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeFilter {
    #[default]
    Any,
    Day,
    Week,
}

impl TimeFilter {
    pub const ALL: [Self; 3] = [Self::Any, Self::Day, Self::Week];
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::Day => "24 hours",
            Self::Week => "7 days",
        }
    }
    fn days(self) -> Option<i64> {
        match self {
            Self::Any => None,
            Self::Day => Some(1),
            Self::Week => Some(7),
        }
    }
}

fn encode(value: &str) -> String {
    crate::client::ApiClient::path_segment(value)
}

/// `GET /api/traces`: the web sends the literal `desktop` conversation for "This
/// conversation", and `from` counts back from when the browser was opened.
pub fn traces_path(
    scope: TraceScope,
    status: StatusFilter,
    time: TimeFilter,
    offset: usize,
    opened_at: DateTime<Utc>,
) -> String {
    let mut path = format!("/api/traces?limit={PAGE}&offset={offset}");
    if scope == TraceScope::Conversation {
        path.push_str("&conversationId=desktop");
    }
    if let Some(s) = status.value() {
        path.push_str(&format!("&status={s}"));
    }
    if let Some(days) = time.days() {
        let from = (opened_at - chrono::Duration::days(days))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        path.push_str(&format!("&from={}", encode(&from)));
    }
    path
}

pub fn trace_path(trace_id: &str) -> String {
    format!("/api/traces/{}", encode(trace_id))
}

pub fn context_path(trace_id: &str, span_id: &str) -> String {
    format!(
        "/api/traces/{}/spans/{}/context",
        encode(trace_id),
        encode(span_id)
    )
}

/// Refresh period of an open trace: faster while a span still runs.
pub fn detail_refresh_ms(detail: Option<&TraceDetail>) -> u64 {
    match detail {
        Some(d) if d.spans.iter().any(Span::is_running) => 2_000,
        _ => 5_000,
    }
}

pub fn pager_label(offset: usize, total: f64) -> Option<String> {
    let total = total.max(0.0) as usize;
    (total > PAGE).then(|| format!("{}–{}", offset + 1, (offset + PAGE).min(total)))
}

// ---------- Formatting ----------

pub fn integer(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => {
            let n = v.round() as i64;
            let digits = n.unsigned_abs().to_string();
            let mut out = String::new();
            for (i, ch) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i).is_multiple_of(3) {
                    out.push(',');
                }
                out.push(ch);
            }
            if n < 0 { format!("-{out}") } else { out }
        }
        _ => UNAVAILABLE.to_owned(),
    }
}

pub fn trace_duration(ms: Option<f64>) -> String {
    match ms {
        Some(ms) if ms < 1000.0 => format!("{} ms", ms.round() as i64),
        Some(ms) => format!("{:.2} s", ms / 1000.0),
        None => UNAVAILABLE.to_owned(),
    }
}

pub fn trace_cost(micro: Option<f64>) -> String {
    match micro {
        Some(m) => format!("${:.6}", m / 1_000_000.0),
        None => UNAVAILABLE.to_owned(),
    }
}

fn parse_time(iso: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// Local date and time of an ISO stamp, or the stamp itself when it does not parse.
pub fn local_time(iso: &str) -> String {
    parse_time(iso)
        .map(|t| {
            t.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| iso.to_owned())
}

pub fn history_line(t: &TraceRoot) -> String {
    let mut line = format!(
        "{} · {} · {} spans",
        local_time(&t.started_at),
        trace_duration(t.duration_ms),
        integer(Some(t.span_count))
    );
    if let Some(c) = t.cost_micro_usd {
        line.push_str(&format!(" · {}", trace_cost(Some(c))));
    }
    line
}

// ---------- Trace tree ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpanFilter {
    #[default]
    All,
    Failures,
    Llm,
    Tools,
}

impl SpanFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Failures, Self::Llm, Self::Tools];
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All spans",
            Self::Failures => "Failures",
            Self::Llm => "LLM calls",
            Self::Tools => "Tool calls",
        }
    }
    fn keeps(self, s: &Span) -> bool {
        match self {
            Self::All => true,
            Self::Failures => s.is_failure(),
            Self::Llm => s.kind == "llm_call",
            Self::Tools => s.kind == "tool_call",
        }
    }
}

pub const NO_SPANS: &str = "No spans match. Try another span filter.";
pub const NO_TRACES: &str = "No traces match";
const MAX_DEPTH: usize = 12;

impl TraceDetail {
    pub fn root(&self) -> Option<&Span> {
        self.spans
            .iter()
            .find(|s| s.parent_span_id.is_none())
            .or_else(|| self.spans.first())
    }

    fn children(&self) -> HashMap<&str, Vec<&Span>> {
        let ids: HashSet<&str> = self.spans.iter().map(|s| s.span_id.as_str()).collect();
        let mut map: HashMap<&str, Vec<&Span>> = HashMap::new();
        for s in &self.spans {
            if let Some(p) = s.parent_span_id.as_deref().filter(|p| ids.contains(p)) {
                map.entry(p).or_default().push(s);
            }
        }
        for list in map.values_mut() {
            list.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        }
        map
    }

    /// Root-cause walk of a failed root: the child named by `causedBySpanId`, else the
    /// first failed child, down to the last failed span.
    pub fn failure_path(&self) -> Vec<String> {
        let Some(root) = self.root().filter(|r| r.status == "error") else {
            return Vec::new();
        };
        let children = self.children();
        let mut path = vec![root.span_id.clone()];
        let mut at = root;
        loop {
            let kids = children
                .get(at.span_id.as_str())
                .cloned()
                .unwrap_or_default();
            let caused = at.attr("causedBySpanId").and_then(Value::as_str);
            let next = kids
                .iter()
                .find(|k| Some(k.span_id.as_str()) == caused)
                .or_else(|| kids.iter().find(|k| k.status == "error"));
            match next {
                Some(n) if !path.contains(&n.span_id) => {
                    path.push(n.span_id.clone());
                    at = n;
                }
                _ => break,
            }
        }
        path
    }

    /// Where a failed trace failed: the end of its failure path (the root itself when no
    /// child failed).
    pub fn failure_span(&self) -> Option<&Span> {
        self.span(self.failure_path().last()?)
    }

    pub fn span(&self, id: &str) -> Option<&Span> {
        self.spans.iter().find(|s| s.span_id == id)
    }

    /// The span selected when a trace opens: its root cause, else its root.
    pub fn default_selection(&self) -> Option<String> {
        self.failure_span()
            .or_else(|| self.root())
            .map(|s| s.span_id.clone())
    }

    /// Rows to draw: depth-first under "All spans" (minus collapsed subtrees), a flat list
    /// under the other filters.
    pub fn rows(&self, filter: SpanFilter, collapsed: &HashSet<String>) -> Vec<SpanRow> {
        let children = self.children();
        if filter != SpanFilter::All {
            let mut flat: Vec<&Span> = self.spans.iter().filter(|s| filter.keeps(s)).collect();
            flat.sort_by(|a, b| a.started_at.cmp(&b.started_at));
            return flat
                .into_iter()
                .map(|s| SpanRow {
                    span_id: s.span_id.clone(),
                    depth: 0,
                    // A flat list has nothing to fold.
                    has_children: false,
                })
                .collect();
        }
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        let tops: Vec<&Span> = {
            let ids: HashSet<&str> = self.spans.iter().map(|s| s.span_id.as_str()).collect();
            let mut t: Vec<&Span> = self
                .spans
                .iter()
                .filter(|s| s.parent_span_id.as_deref().is_none_or(|p| !ids.contains(p)))
                .collect();
            t.sort_by(|a, b| a.started_at.cmp(&b.started_at));
            t
        };
        fn walk<'a>(
            s: &'a Span,
            depth: usize,
            children: &HashMap<&str, Vec<&'a Span>>,
            collapsed: &HashSet<String>,
            seen: &mut HashSet<String>,
            rows: &mut Vec<SpanRow>,
        ) {
            if !seen.insert(s.span_id.clone()) {
                return;
            }
            let kids = children.get(s.span_id.as_str());
            rows.push(SpanRow {
                span_id: s.span_id.clone(),
                depth: depth.min(MAX_DEPTH),
                has_children: kids.is_some(),
            });
            if collapsed.contains(&s.span_id) {
                return;
            }
            for k in kids.into_iter().flatten() {
                walk(k, depth + 1, children, collapsed, seen, rows);
            }
        }
        for t in tops {
            walk(t, 0, &children, collapsed, &mut seen, &mut rows);
        }
        rows
    }

    fn extent(&self) -> Option<(DateTime<Utc>, f64)> {
        let start = parse_time(&self.root()?.started_at)?;
        let end = self
            .spans
            .iter()
            .filter_map(|s| {
                let st = parse_time(&s.started_at)?;
                Some(
                    match (s.ended_at.as_deref().and_then(parse_time), s.duration_ms) {
                        (Some(e), _) => e,
                        (None, Some(d)) => st + chrono::Duration::milliseconds(d as i64),
                        (None, None) => st,
                    },
                )
            })
            .max()?;
        let ms = (end - start).num_milliseconds() as f64;
        Some((start, ms.max(1.0)))
    }

    /// Waterfall bar `(left, width)` as fractions of the trace; a span still running
    /// reaches the end.
    pub fn bar(&self, span: &Span) -> Option<(f32, f32)> {
        let (start, extent) = self.extent()?;
        let at = parse_time(&span.started_at)?;
        let left = (((at - start).num_milliseconds() as f64) / extent).clamp(0.0, 1.0);
        let width = match span.duration_ms {
            Some(d) => (d / extent).max(0.008),
            None => 1.0 - left,
        };
        Some((left as f32, width.min(1.0 - left).max(0.008) as f32))
    }

    pub fn summary_line(&self) -> String {
        let Some(root) = self.root() else {
            return String::new();
        };
        let llm: Vec<&Span> = self.spans.iter().filter(|s| s.kind == "llm_call").collect();
        let mut line = format!(
            "{} · {} · {} spans · {} LLM calls",
            local_time(&root.started_at),
            trace_duration(root.duration_ms),
            integer(Some(self.spans.len() as f64)),
            integer(Some(llm.len() as f64))
        );
        let sum = |f: fn(&Span) -> Option<f64>| {
            let v: Vec<f64> = llm.iter().filter_map(|s| f(s)).collect();
            (!v.is_empty()).then(|| v.iter().sum::<f64>())
        };
        let (input, output) = (sum(|s| s.prompt_tokens), sum(|s| s.completion_tokens));
        if input.is_some() || output.is_some() {
            line.push_str(&format!(
                " · {} in / {} out",
                integer(input),
                integer(output)
            ));
        }
        if let Some(c) = sum(|s| s.cost_micro_usd) {
            line.push_str(&format!(" · {}", trace_cost(Some(c))));
        }
        line
    }

    pub fn failure_link(&self) -> Option<String> {
        let s = self.failure_span()?;
        Some(format!(
            "Failed at {} “{}” · {}",
            s.kind,
            s.name,
            s.failure_class.clone().unwrap_or_else(|| s.status.clone())
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanRow {
    pub span_id: String,
    pub depth: usize,
    pub has_children: bool,
}

pub fn row_tokens(s: &Span) -> String {
    match s.prompt_tokens {
        Some(p) => format!("{} / {}", integer(Some(p)), integer(s.completion_tokens)),
        None => String::new(),
    }
}

/// The detail sections, each with only the rows that have a value; empty sections drop.
pub fn detail_sections(s: &Span) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    let some = |v: Option<String>| v.filter(|v| !v.is_empty());
    let n = |v: Option<f64>| v.map(|v| integer(Some(v)));
    let sections = vec![
        (
            "Timing",
            vec![
                ("Started", some(Some(local_time(&s.started_at)))),
                (
                    "Ended",
                    Some(
                        s.ended_at
                            .as_deref()
                            .map(local_time)
                            .unwrap_or_else(|| UNAVAILABLE.to_owned()),
                    ),
                ),
                ("Duration", Some(trace_duration(s.duration_ms))),
            ],
        ),
        (
            "Model",
            vec![
                ("Provider", some(s.provider.clone())),
                ("Model", some(s.model.clone())),
                ("Auth", some(s.auth_method.clone())),
                ("Prompt tokens", n(s.prompt_tokens)),
                ("Completion tokens", n(s.completion_tokens)),
                ("Cache read", n(s.cache_read_tokens)),
                ("Cache write", n(s.cache_write_tokens)),
                ("Cost", s.cost_micro_usd.map(|c| trace_cost(Some(c)))),
            ],
        ),
        (
            "Attribution",
            vec![
                ("Conversation", some(s.conversation_id.clone())),
                ("Agent", some(s.agent_id.clone())),
                ("Span", some(Some(s.span_id.clone()))),
                ("Retention", s.retention_pin.then(|| "Pinned".to_owned())),
            ],
        ),
    ];
    sections
        .into_iter()
        .map(|(title, rows)| {
            (
                title,
                rows.into_iter()
                    .filter_map(|(l, v)| v.map(|v| (l, v)))
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

/// Input, Output and Attributes text blocks, each only when it has text.
pub fn detail_blocks(s: &Span) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (label, text) in [("Input", &s.input_excerpt), ("Output", &s.output_excerpt)] {
        if let Some(t) = text.as_ref().filter(|t| !t.is_empty()) {
            out.push((label, t.clone()));
        }
    }
    if let Some(a) = s
        .attributes
        .as_ref()
        .filter(|a| !a.is_null() && a.as_object().is_none_or(|o| !o.is_empty()))
    {
        out.push((
            "Attributes",
            serde_json::to_string_pretty(a).unwrap_or_default(),
        ));
    }
    out
}

// ---------- Context ----------

/// Prompt parts in the order and words of the web context view.
pub const CONTEXT_PARTS: [(&str, &str, usize); 8] = [
    ("l1Static", "System prompt", 1),
    ("l2Slow", "Workspace instructions", 2),
    ("l3Fast", "Session context", 3),
    ("toolDefinitions", "Tool definitions", 4),
    ("history", "Messages", 5),
    ("ephemeralContext", "Attached context", 6),
    ("toolResults", "Tool results", 7),
    ("unattributed", "Other input", 8),
];

const CONTEXT_PURPOSES: [&str; 3] = ["chat", "tool_loop", "wrap_up"];

/// Metrics count only when measured after the last compaction.
pub fn live_metrics(m: Option<&ConversationMetrics>) -> Option<&ConversationMetrics> {
    let m = m?;
    let Some(compacted) = m.compacted_at.as_deref() else {
        return Some(m);
    };
    // Compared as instants (offsets may differ); a compaction with no measurement since,
    // or one that cannot be ordered, leaves nothing current.
    match (
        parse_time(compacted),
        m.measured_at.as_deref().and_then(parse_time),
    ) {
        (Some(c), Some(at)) if c < at => Some(m),
        _ => None,
    }
}

/// The latest successful primary model call of the conversation: a direct child of the
/// root, same conversation, model and provider, purpose chat, tool loop or wrap-up.
pub fn context_span<'a>(
    trace: &'a TraceDetail,
    conversation_id: &str,
    metrics: Option<&ConversationMetrics>,
) -> Option<&'a Span> {
    let root = trace.spans.iter().find(|s| {
        s.parent_span_id.is_none() && s.conversation_id.as_deref() == Some(conversation_id)
    })?;
    let model = metrics.map(|m| m.model.as_str()).or(root.model.as_deref());
    let provider = metrics
        .and_then(|m| m.provider.as_deref())
        .or(root.provider.as_deref());
    trace
        .spans
        .iter()
        .filter(|s| {
            s.kind == "llm_call"
                && s.status == "ok"
                && s.conversation_id.as_deref() == Some(conversation_id)
                && s.parent_span_id.as_deref() == Some(root.span_id.as_str())
                && model.is_none_or(|m| s.model.as_deref() == Some(m))
                && provider.is_none_or(|p| s.provider.as_deref() == Some(p))
                && s.attr("purpose")
                    .and_then(Value::as_str)
                    .is_some_and(|p| CONTEXT_PURPOSES.contains(&p))
        })
        .max_by(|a, b| a.started_at.cmp(&b.started_at))
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ContextReading {
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub cache_rate: Option<f64>,
    /// The eight parts, only when every one was recorded (and, when scaled, they add up).
    pub parts: Option<[f64; 8]>,
    pub estimated: bool,
}

pub fn context_reading(
    metrics: Option<&ConversationMetrics>,
    span: Option<&Span>,
) -> ContextReading {
    let used = metrics
        .and_then(|m| m.context_tokens)
        .map(|v| v as f64)
        // A missing completion count adds nothing (web); a missing prompt count is unknown.
        .or_else(|| Some(span?.prompt_tokens? + span?.completion_tokens.unwrap_or(0.0)));
    let limit = metrics
        .and_then(|m| m.limit_tokens)
        .filter(|l| *l > 0)
        .map(|l| l as f64);
    // The turn's own input and cache reads, as recorded on the conversation.
    let cache_rate = metrics.and_then(|m| {
        let (p, c) = (m.prompt_tokens as f64, m.cache_read_tokens? as f64);
        (p > 0.0 && c >= 0.0 && c <= p).then(|| c / p * 100.0)
    });
    let breakdown = span.and_then(|s| s.attr("promptBreakdown"));
    let scaled = span
        .and_then(|s| s.attr("breakdownScaled"))
        .and_then(Value::as_bool);
    let parts = breakdown.and_then(|b| {
        let mut out = [0.0; 8];
        for (i, (key, _, _)) in CONTEXT_PARTS.iter().enumerate() {
            let v = b.get(*key)?;
            out[i] = if *key == "toolDefinitions" {
                v.get("total").unwrap_or(v).as_f64()?
            } else {
                v.as_f64()?
            };
        }
        if scaled == Some(true) {
            let prompt = span?.prompt_tokens?;
            if (out.iter().sum::<f64>() - prompt).abs() > 8.0 {
                return None;
            }
        }
        Some(out)
    });
    ContextReading {
        used,
        limit,
        cache_rate,
        parts,
        estimated: scaled == Some(false),
    }
}

impl ContextReading {
    pub fn share(&self) -> Option<f64> {
        Some(self.used? / self.limit? * 100.0)
    }

    pub fn title(&self) -> String {
        match (self.used, self.share()) {
            (None, _) => "Context unavailable".to_owned(),
            (Some(_), Some(p)) => format!("{p:.1}% used"),
            (Some(_), None) if self.estimated => "Estimated context".to_owned(),
            (Some(_), None) if self.parts.is_some() => "Context used".to_owned(),
            (Some(_), None) => "Recorded context".to_owned(),
        }
    }

    fn approx(&self) -> &'static str {
        if self.estimated { "≈" } else { "" }
    }

    pub fn amount(&self) -> String {
        match (self.used, self.limit) {
            (None, _) => UNAVAILABLE.to_owned(),
            (Some(u), Some(l)) => format!("{}{} / {}", self.approx(), compact(u), compact(l)),
            (Some(u), None) => format!("{}{} tokens", self.approx(), compact(u)),
        }
    }

    pub fn cache_line(&self) -> String {
        if self.estimated {
            return "Estimate".to_owned();
        }
        self.cache_rate
            .map_or("Unavailable".to_owned(), |r| format!("{r:.1}% cached"))
    }

    /// Meter segments `(label, colour index, tokens, fraction of the bar)`; one "Used
    /// context" segment when the parts were not recorded. `None` without a limit.
    pub fn segments(&self) -> Option<Vec<(&'static str, usize, f64, f32)>> {
        let (used, limit) = (self.used?, self.limit?);
        let items: Vec<(&'static str, usize, f64)> = match self.parts {
            Some(parts) => CONTEXT_PARTS
                .iter()
                .zip(parts)
                .map(|((_, l, c), v)| (*l, *c, v))
                .collect(),
            None => vec![("Used context", 1, used)],
        };
        let sum: f64 = items.iter().map(|i| i.2).sum();
        let scale = limit.max(sum).max(used).max(1.0);
        Some(
            items
                .into_iter()
                .map(|(l, c, v)| (l, c, v, (v / scale) as f32))
                .collect(),
        )
    }

    /// Breakdown rows `(label, colour, amount, share of the window)`, then Free space. As on
    /// the web, part amounts and shares are approximate ("≈") when split into parts or
    /// estimated; shares keep one decimal.
    pub fn rows(&self) -> Vec<(&'static str, usize, String, String)> {
        let pct = |v: f64, approx: bool| match self.limit {
            Some(l) => format!("{}{:.1}%", if approx { "≈" } else { "" }, v / l * 100.0),
            None => UNAVAILABLE.to_owned(),
        };
        let approx = self.parts.is_some() || self.estimated;
        let amount =
            |v: f64, approx: bool| format!("{}{}", if approx { "≈" } else { "" }, compact(v));
        let mut rows: Vec<(&'static str, usize, String, String)> = match (self.parts, self.used) {
            (Some(parts), _) => CONTEXT_PARTS
                .iter()
                .zip(parts)
                .map(|((_, l, c), v)| (*l, *c, amount(v, approx), pct(v, approx)))
                .collect(),
            (None, Some(u)) => vec![("Used context", 1, amount(u, approx), pct(u, approx))],
            (None, None) => Vec::new(),
        };
        if let (Some(u), Some(l)) = (self.used, self.limit) {
            let free = (l - u).max(0.0);
            rows.push((
                "Free space",
                0,
                amount(free, self.estimated),
                pct(free, self.estimated),
            ));
        }
        rows
    }
}

/// Compact notation with at most one decimal (web `Intl` compact).
pub fn compact(v: f64) -> String {
    let (n, unit) = match v.abs() {
        a if a >= 1e9 => (v / 1e9, "B"),
        a if a >= 1e6 => (v / 1e6, "M"),
        a if a >= 1e3 => (v / 1e3, "K"),
        _ => (v, ""),
    };
    let text = format!("{:.1}", (n * 10.0).round() / 10.0);
    let text = text.strip_suffix(".0").unwrap_or(&text);
    format!("{text}{unit}")
}

pub const NOT_MEASURED: &str = "Context not measured yet. Send a message to collect usage.";
pub const REFRESHED: &str = "Context refreshed. Usage updates after the next reply.";

/// Activity Monitor is on screen (and so polled) only while expanded, in an open bot panel
/// of Dino on the chat page, with Developer mode on.
pub fn activity_on_screen(
    expanded: bool,
    panel_open: bool,
    developer_mode: bool,
    bot: Option<&str>,
    chat_page: bool,
) -> bool {
    expanded && panel_open && developer_mode && bot.unwrap_or("main") == "main" && chat_page
}

/// Why Compact session cannot run, or `None` when it can (web `ContextActions` title; a
/// request in flight or done disables the button without changing it).
pub fn compact_blocked(run_active: bool, share: Option<f64>) -> Option<&'static str> {
    if run_active {
        Some("Wait for the current run to finish")
    } else if share.is_none_or(|s| s <= 75.0) {
        Some("Available when context usage exceeds 75%")
    } else {
        None
    }
}

pub const COMPACT_HINT: &str = "Summarize older context while keeping your chat history";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ContextSection {
    pub label: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ContextSnapshot {
    pub sections: Vec<ContextSection>,
}

pub const SNAPSHOT_MISSING: &str =
    "Detailed context was not saved for this request. New messages record it automatically.";
pub const SNAPSHOT_TRUNCATED: &str = "This section was shortened to fit the saved context limit.";
pub const SNAPSHOT_EMPTY: &str = "No text in this section.";
pub const SNAPSHOT_FOOTER: &str = "Captured before provider formatting. Credentials are redacted.";

/// One block of the formatted view: an optional heading, its text, and (tool definitions)
/// the tool's parameter schema, pretty-printed.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub heading: Option<String>,
    pub body: String,
    pub schema: Option<String>,
}

const ROLES: [&str; 4] = ["User", "Assistant", "Tool", "System"];

/// A fence marker (3+ backticks or tildes) at the start of a line.
fn fence_marker(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let ch = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|c| *c == ch).count();
    (n >= 3).then(|| &t[..n])
}

/// Tracks code fences: a closing marker uses the same character and is at least as long.
fn toggle_fence<'a>(fence: &mut Option<&'a str>, line: &'a str) -> bool {
    match (fence_marker(line), *fence) {
        (Some(m), None) => {
            *fence = Some(m);
            true
        }
        (Some(m), Some(open)) if m.starts_with(&open[..1]) && m.len() >= open.len() => {
            *fence = None;
            true
        }
        _ => false,
    }
}

/// Web `contextBlocks`: tool definitions split into name, description and the one-line
/// JSON schema after them; Messages, Attached context and Tool results split on a bare
/// role line between blank lines, outside code fences; anything else is one block.
pub fn format_section(label: &str, content: &str) -> Vec<Block> {
    let lines: Vec<&str> = content.split('\n').collect();
    let mut blocks = Vec::new();
    if label == "Tool definitions" {
        let mut pending: Vec<&str> = Vec::new();
        for line in &lines {
            pending.push(line);
            if !line.starts_with('{') {
                continue;
            }
            let Ok(schema) = serde_json::from_str::<Value>(line) else {
                continue; // A partial schema stays visible as text.
            };
            if !schema.is_object() {
                continue;
            }
            let text = pending[..pending.len() - 1].join("\n");
            let text = text.trim();
            let Some((name, body)) = text.split_once('\n') else {
                continue;
            };
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
            {
                continue;
            }
            blocks.push(Block {
                heading: Some(name.to_owned()),
                body: body.to_owned(),
                schema: Some(serde_json::to_string_pretty(&schema).unwrap_or_default()),
            });
            pending.clear();
        }
        let rest = pending.join("\n");
        if !rest.trim().is_empty() {
            blocks.push(Block {
                heading: None,
                body: format_text(rest.trim()),
                schema: None,
            });
        }
        return blocks;
    }
    if matches!(label, "Messages" | "Attached context" | "Tool results") {
        let mut current = Block {
            heading: None,
            body: String::new(),
            schema: None,
        };
        let mut fence: Option<&str> = None;
        for (i, line) in lines.iter().enumerate() {
            toggle_fence(&mut fence, line);
            let is_role = fence.is_none()
                && ROLES.contains(line)
                && (i == 0 || lines[i - 1].is_empty())
                && lines.get(i + 1).is_some_and(|l| l.is_empty());
            if is_role {
                if !current.body.trim().is_empty() || current.heading.is_some() {
                    current.body = format_text(current.body.trim());
                    blocks.push(current);
                }
                current = Block {
                    heading: Some((*line).to_owned()),
                    body: String::new(),
                    schema: None,
                };
            } else {
                current.body.push_str(line);
                current.body.push('\n');
            }
        }
        if !current.body.trim().is_empty() || current.heading.is_some() {
            current.body = format_text(current.body.trim());
            blocks.push(current);
        }
        return blocks;
    }
    vec![Block {
        heading: None,
        body: format_text(content),
        schema: None,
    }]
}

/// Web `formatContextText`: a complete standalone JSON line outside a fence is
/// pretty-printed; code and partial values stay as they are.
pub fn format_text(content: &str) -> String {
    let mut fence: Option<&str> = None;
    content
        .split('\n')
        .map(|line| {
            if toggle_fence(&mut fence, line) {
                return line.to_owned();
            }
            let t = line.trim();
            if fence.is_none()
                && (t.starts_with('{') || t.starts_with('['))
                && let Ok(v) = serde_json::from_str::<Value>(line)
                && (v.is_object() || v.is_array())
            {
                return serde_json::to_string_pretty(&v).unwrap_or_else(|_| line.to_owned());
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------- Activity Monitor ----------

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HostMetrics {
    pub cpu_usage_percent: Option<f64>,
    pub memory_used_bytes: Option<f64>,
    pub memory_total_bytes: Option<f64>,
    pub swap_used_bytes: Option<f64>,
    pub swap_total_bytes: Option<f64>,
    pub uptime_secs: Option<f64>,
}

pub const HOST_PATH: &str = "/api/system/host-metrics";
pub const HOST_REFRESH_MS: u64 = 2_000;
pub const HOST_MEASURING: &str = "Measuring host activity…";

impl HostMetrics {
    /// `(label, value, bar fraction)` for CPU, Memory and Swap.
    pub fn rows(&self) -> [(&'static str, String, Option<f32>); 3] {
        let gib = |v: f64| format!("{:.1}", v / 1024f64.powi(3));
        let pair = |used: Option<f64>, total: Option<f64>| match (used, total) {
            (Some(u), Some(t)) => (
                format!("{} / {} GiB", gib(u), gib(t)),
                (t > 0.0).then(|| (u / t).clamp(0.0, 1.0) as f32),
            ),
            _ => ("Unavailable".to_owned(), None),
        };
        let (mem, mem_bar) = pair(self.memory_used_bytes, self.memory_total_bytes);
        let (swap, swap_bar) = pair(self.swap_used_bytes, self.swap_total_bytes);
        [
            (
                "CPU",
                self.cpu_usage_percent
                    .map_or("Unavailable".to_owned(), |c| format!("{c:.1}%")),
                self.cpu_usage_percent
                    .map(|c| (c / 100.0).clamp(0.0, 1.0) as f32),
            ),
            ("Memory", mem, mem_bar),
            ("Swap", swap, swap_bar),
        ]
    }

    pub fn uptime(&self) -> String {
        let Some(secs) = self.uptime_secs else {
            return "Unavailable".to_owned();
        };
        let secs = secs.max(0.0) as u64;
        let (d, h, m) = (secs / 86_400, secs % 86_400 / 3_600, secs % 3_600 / 60);
        if d > 0 {
            format!("{d}d {h}h {m}m")
        } else {
            format!("{h}h {m}m")
        }
    }
}

pub fn host_error_line(has_sample: bool) -> String {
    format!(
        "{}Host metrics unavailable.",
        if has_sample {
            "Showing the last sample. "
        } else {
            ""
        }
    )
}

pub fn host_summary(has_data: bool, failed: bool) -> &'static str {
    if failed {
        "Offline"
    } else if has_data {
        "Live · 2s"
    } else {
        "Loading…"
    }
}
