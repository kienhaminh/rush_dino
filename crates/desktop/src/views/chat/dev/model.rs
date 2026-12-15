//! Trace routes, span filtering and display formatting.
//! A value the server did not send stays `None` and shows as unavailable, never as zero.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use serde_json::Value;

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
