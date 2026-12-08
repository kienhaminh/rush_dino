//! Rules of the Developer-mode Metrics tabs that read the analysis routes (web
//! `analysis-api.ts`, `analysisMeta.ts`, `BreakdownPanel`, `ComparePanel`,
//! `BottlenecksPanel`, `MetricsCache`). Missing figures stay `None` and read "—".

use std::collections::BTreeMap;

use serde::Deserialize;

use super::model::{MetricsRange, UNAVAILABLE, compact, duration, label, money, number, percent};
use crate::client::ApiClient;

/// The tabs; only Overview shows without Developer mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MetricsTab {
    #[default]
    Overview,
    Tools,
    Cache,
    Breakdown,
    Compare,
    Bottlenecks,
}

impl MetricsTab {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Tools,
        Self::Cache,
        Self::Breakdown,
        Self::Compare,
        Self::Bottlenecks,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Tools => "Tools",
            Self::Cache => "Cache",
            Self::Breakdown => "Breakdown",
            Self::Compare => "Compare",
            Self::Bottlenecks => "Bottlenecks",
        }
    }
}

/// The tab on screen: a hidden tab (Developer mode off) shows Overview.
pub fn visible_tab(chosen: MetricsTab, developer_mode: bool) -> MetricsTab {
    if developer_mode {
        chosen
    } else {
        MetricsTab::Overview
    }
}

fn query<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", k.as_ref(), ApiClient::path_segment(v.as_ref())))
        .collect::<Vec<_>>()
        .join("&")
}

// ---------- Cache ----------

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CacheConversation {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CachePoint {
    pub call_index: f64,
    pub model: String,
    pub prompt_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub uncached_tokens: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CacheSummary {
    pub calls: Option<f64>,
    pub reported_calls: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub hit_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptCacheReport {
    pub conversations: Vec<CacheConversation>,
    pub selected_conversation_id: Option<String>,
    pub points: Vec<CachePoint>,
    pub summary: CacheSummary,
    pub truncated: bool,
}

pub const CACHE_INTRO: &str = "Provider-reported input per model call. Missing cache reports leave gaps; shorter prompts do not count as cache hits.";
pub const CACHE_TRUNCATED: &str =
    "Showing the latest 500 calls; summary includes all calls in this range.";

pub fn cache_path(range: MetricsRange, tz_offset_minutes: i32, conversation: &str) -> String {
    let offset = tz_offset_minutes.to_string();
    let mut pairs = vec![
        ("range", range.as_str()),
        ("tzOffsetMinutes", offset.as_str()),
    ];
    if !conversation.is_empty() {
        pairs.push(("conversationId", conversation));
    }
    format!("/api/metrics/prompt-cache?{}", query(&pairs))
}

pub fn conversation_title(c: &CacheConversation) -> String {
    if c.title.trim().is_empty() {
        "Untitled conversation".to_owned()
    } else {
        c.title.clone()
    }
}

impl PromptCacheReport {
    /// "Call 12 · gpt-6.2-sol · 41K input · 30K cached" for the latest call.
    pub fn last_call_line(&self) -> Option<String> {
        let p = self.points.last()?;
        let cached = match p.cache_read_tokens {
            Some(v) => format!("{} cached", compact(Some(v))),
            None => "Cache not reported".to_owned(),
        };
        Some(format!(
            "Call {} · {} · {} input · {cached}",
            number(Some(p.call_index)),
            p.model,
            compact(p.prompt_tokens)
        ))
    }

    pub fn summary_line(&self) -> String {
        let s = &self.summary;
        format!(
            "{} tokens read from cache · Cache reported for {} of {} measured calls. Cache writes count as input not read from cache.",
            compact(s.cache_read_tokens),
            number(s.reported_calls),
            number(s.calls)
        )
    }
}

// ---------- Compare / Breakdown ----------

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokensPerTurn {
    pub prompt: Option<f64>,
    pub completion: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CohortFigures {
    pub calls: f64,
    pub turns: f64,
    pub tokens_per_turn: TokensPerTurn,
    pub cache_hit_rate: Option<f64>,
    pub cost_per_turn_micro_usd: Option<f64>,
    pub latency_p50_ms: Option<f64>,
    pub latency_p95_ms: Option<f64>,
    pub llm_iterations_per_turn: Option<f64>,
    pub tool_calls_per_turn: Option<f64>,
    pub failure_rate: Option<f64>,
    pub mean_prompt_breakdown: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CohortDelta {
    pub calls: Option<f64>,
    pub turns: Option<f64>,
    pub tokens_per_turn: TokensPerTurn,
    pub cache_hit_rate: Option<f64>,
    pub cost_per_turn_micro_usd: Option<f64>,
    pub latency_p50_ms: Option<f64>,
    pub latency_p95_ms: Option<f64>,
    pub llm_iterations_per_turn: Option<f64>,
    pub tool_calls_per_turn: Option<f64>,
    pub failure_rate: Option<f64>,
    pub mean_prompt_breakdown: BTreeMap<String, Option<f64>>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Cohort {
    pub figures: CohortFigures,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CohortGroup {
    pub key: Option<String>,
    pub figures: CohortFigures,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompareResponse {
    pub rolled_up_through: Option<String>,
    pub a: Option<Cohort>,
    pub b: Option<Cohort>,
    pub delta: Option<CohortDelta>,
    pub groups: Option<Vec<CohortGroup>>,
}

/// Prompt parts in the web's order, with their chart colour (1–8).
pub const PROMPT_PARTS: [(&str, &str, usize); 8] = [
    ("l1Static", "L1 static", 6),
    ("l2Slow", "L2 slow", 4),
    ("l3Fast", "L3 fast", 7),
    ("toolDefinitions", "Tool definitions", 3),
    ("history", "History", 2),
    ("ephemeralContext", "Ephemeral context", 1),
    ("toolResults", "Tool results", 5),
    ("unattributed", "Unattributed", 8),
];

pub fn prompt_part_label(part: &str) -> String {
    PROMPT_PARTS
        .iter()
        .find(|(key, _, _)| *key == part)
        .map(|(_, l, _)| (*l).to_owned())
        .unwrap_or_else(|| label(part))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupBy {
    #[default]
    Day,
    Agent,
    Model,
}

impl GroupBy {
    pub const ALL: [Self; 3] = [Self::Day, Self::Agent, Self::Model];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Agent => "agent",
            Self::Model => "model",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Agent => "Agent",
            Self::Model => "Model",
        }
    }
}

pub const BREAKDOWN_EMPTY: &str = "No LLM calls with a prompt breakdown in this range.";
pub const BREAKDOWN_ZERO: &str =
    "Prompt breakdowns were recorded, with zero tokens across the selected parts.";

pub fn breakdown_note(by: GroupBy) -> String {
    let utc = if by == GroupBy::Day {
        "Day groups use UTC. "
    } else {
        ""
    };
    format!(
        "{utc}Mean prompt breakdown is estimated per call; totals multiply each mean by its group’s call count. Skill and agent indexes are part of L2 slow."
    )
}

/// `/api/metrics/compare?from=…&groupBy=…` (Breakdown, and the Compare value lists).
pub fn groups_path(from: &str, by: &str) -> String {
    format!(
        "/api/metrics/compare?{}",
        query(&[("from", from), ("groupBy", by)])
    )
}

pub fn has_breakdown(groups: &[CohortGroup]) -> bool {
    groups
        .iter()
        .any(|g| g.figures.calls > 0.0 && !g.figures.mean_prompt_breakdown.is_empty())
}

/// One prompt part's tokens in one group: its mean per call times the group's calls.
pub fn group_part_tokens(group: &CohortGroup, part: &str) -> f64 {
    group
        .figures
        .mean_prompt_breakdown
        .get(part)
        .copied()
        .unwrap_or(0.0)
        * group.figures.calls
}

/// Each part's total over all groups, in `PROMPT_PARTS` order.
pub fn prompt_totals(groups: &[CohortGroup]) -> Vec<f64> {
    PROMPT_PARTS
        .iter()
        .map(|(key, _, _)| groups.iter().map(|g| group_part_tokens(g, key)).sum())
        .collect()
}

/// "Nov 30" for a UTC day key, the raw key otherwise, "Unattributed" when empty.
pub fn group_label(key: Option<&str>, by: GroupBy) -> String {
    match key.filter(|k| !k.is_empty()) {
        None => "Unattributed".to_owned(),
        Some(k) if by == GroupBy::Day => chrono::NaiveDate::parse_from_str(k, "%Y-%m-%d")
            .map(|d| d.format("%b %-d").to_string())
            .unwrap_or_else(|_| k.to_owned()),
        Some(k) => k.to_owned(),
    }
}

/// A cohort: model, agent and purpose, each optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CohortFilter {
    pub model: String,
    pub agent: String,
    pub purpose: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    Model,
    Agent,
    Purpose,
}

impl Dimension {
    pub const ALL: [Self; 3] = [Self::Model, Self::Agent, Self::Purpose];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::Agent => "agent",
            Self::Purpose => "purpose",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Agent => "Agent",
            Self::Purpose => "Purpose",
        }
    }

    /// How a recorded value reads in the picker (purposes are labelled).
    pub fn value_label(self, value: &str) -> String {
        if self == Self::Purpose {
            label(value)
        } else {
            value.to_owned()
        }
    }
}

impl CohortFilter {
    pub fn get(&self, d: Dimension) -> &str {
        match d {
            Dimension::Model => &self.model,
            Dimension::Agent => &self.agent,
            Dimension::Purpose => &self.purpose,
        }
    }

    pub fn set(&mut self, d: Dimension, value: String) {
        match d {
            Dimension::Model => self.model = value,
            Dimension::Agent => self.agent = value,
            Dimension::Purpose => self.purpose = value,
        }
    }

    pub fn is_empty(&self) -> bool {
        [&self.model, &self.agent, &self.purpose]
            .iter()
            .all(|v| v.trim().is_empty())
    }
}

pub const COMPARE_PROMPT: &str = "Choose at least one filter for cohort A or B to compare them.";
pub const COMPARE_NONE: &str = "The server returned no comparison for these filters.";
pub const NO_VALUES: &str = "No recorded values in this range.";

/// Nothing is compared until one filter is set on either side.
pub fn compare_ready(a: &CohortFilter, b: &CohortFilter) -> bool {
    !a.is_empty() || !b.is_empty()
}

pub fn compare_path(from: &str, a: &CohortFilter, b: &CohortFilter) -> String {
    let mut pairs = vec![("from".to_owned(), from)];
    for (prefix, c) in [("a.", a), ("b.", b)] {
        for (key, value) in [
            ("model", &c.model),
            ("botId", &c.agent),
            ("purpose", &c.purpose),
        ] {
            pairs.push((format!("{prefix}{key}"), value.as_str()));
        }
    }
    format!("/api/metrics/compare?{}", query(&pairs))
}

/// The recorded values one dimension offers, from its groups (empty keys dropped).
pub fn catalog_values(groups: &[CohortGroup]) -> Vec<String> {
    groups
        .iter()
        .filter_map(|g| g.key.clone())
        .filter(|k| !k.is_empty())
        .collect()
}

/// Whether a change in a compare row is better, worse or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Better,
    Worse,
    Neutral,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompareRow {
    pub label: String,
    pub a: String,
    pub b: String,
    pub delta: String,
    pub change: Change,
}

fn signed(v: f64, digits: usize) -> String {
    if v == 0.0 {
        return "0".to_owned();
    }
    let abs = if digits == 0 {
        number(Some(v.abs().round()))
    } else {
        number(Some(v.abs()))
    };
    format!("{}{abs}", if v > 0.0 { "+" } else { "−" })
}

fn opt(f: impl Fn(f64) -> String) -> impl Fn(Option<f64>) -> String {
    move |v| v.map_or_else(|| UNAVAILABLE.to_owned(), &f)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Better {
    Lower,
    Higher,
    Neither,
}

fn change(delta: Option<f64>, better: Better) -> Change {
    match (delta, better) {
        (None, _) | (_, Better::Neither) => Change::Neutral,
        (Some(0.0), _) => Change::Neutral,
        (Some(d), Better::Lower) => {
            if d < 0.0 {
                Change::Better
            } else {
                Change::Worse
            }
        }
        (Some(d), Better::Higher) => {
            if d > 0.0 {
                Change::Better
            } else {
                Change::Worse
            }
        }
    }
}

/// The comparison table, row for row as on the web.
pub fn compare_rows(a: &CohortFigures, b: &CohortFigures, d: &CohortDelta) -> Vec<CompareRow> {
    let count = |v: Option<f64>| number(v);
    let tokens_delta = opt(|v| signed(v, 0));
    let rate_delta = opt(|v| format!("{} pp", signed(v * 100.0, 1)));
    let cost = opt(|v| money(Some(v / 1_000_000.0)));
    let cost_delta = opt(|v| {
        if v == 0.0 {
            money(Some(0.0))
        } else {
            format!(
                "{}{}",
                if v > 0.0 { "+" } else { "−" },
                money(Some(v.abs() / 1_000_000.0))
            )
        }
    });
    let dur_delta = opt(|v| {
        if v == 0.0 {
            "0 ms".to_owned()
        } else {
            format!("{} ms", signed(v, 0))
        }
    });
    let dec_delta = opt(|v| signed(v, 1));
    type Fmt<'a> = &'a dyn Fn(Option<f64>) -> String;
    let row =
        |l: &str, av: Option<f64>, bv: Option<f64>, dv: Option<f64>, f: Fmt, fd: Fmt, better| {
            CompareRow {
                label: l.to_owned(),
                a: f(av),
                b: f(bv),
                delta: fd(dv),
                change: change(dv, better),
            }
        };
    let (at, bt, dt) = (&a.tokens_per_turn, &b.tokens_per_turn, &d.tokens_per_turn);
    let mut rows = vec![
        row(
            "Turns",
            Some(a.turns),
            Some(b.turns),
            d.turns,
            &count,
            &tokens_delta,
            Better::Neither,
        ),
        row(
            "LLM calls",
            Some(a.calls),
            Some(b.calls),
            d.calls,
            &count,
            &tokens_delta,
            Better::Neither,
        ),
        row(
            "Prompt / turn",
            at.prompt,
            bt.prompt,
            dt.prompt,
            &count,
            &tokens_delta,
            Better::Lower,
        ),
        row(
            "Completion / turn",
            at.completion,
            bt.completion,
            dt.completion,
            &count,
            &tokens_delta,
            Better::Lower,
        ),
        row(
            "Cache read / turn",
            at.cache_read,
            bt.cache_read,
            dt.cache_read,
            &count,
            &tokens_delta,
            Better::Higher,
        ),
        row(
            "Cache write / turn",
            at.cache_write,
            bt.cache_write,
            dt.cache_write,
            &count,
            &tokens_delta,
            Better::Neither,
        ),
        row(
            "Cache hit rate",
            a.cache_hit_rate,
            b.cache_hit_rate,
            d.cache_hit_rate,
            &percent,
            &rate_delta,
            Better::Higher,
        ),
        row(
            "Cost / turn",
            a.cost_per_turn_micro_usd,
            b.cost_per_turn_micro_usd,
            d.cost_per_turn_micro_usd,
            &cost,
            &cost_delta,
            Better::Lower,
        ),
        row(
            "Latency p50",
            a.latency_p50_ms,
            b.latency_p50_ms,
            d.latency_p50_ms,
            &duration,
            &dur_delta,
            Better::Lower,
        ),
        row(
            "Latency p95",
            a.latency_p95_ms,
            b.latency_p95_ms,
            d.latency_p95_ms,
            &duration,
            &dur_delta,
            Better::Lower,
        ),
        row(
            "LLM iterations / turn",
            a.llm_iterations_per_turn,
            b.llm_iterations_per_turn,
            d.llm_iterations_per_turn,
            &count,
            &dec_delta,
            Better::Lower,
        ),
        row(
            "Tool calls / turn",
            a.tool_calls_per_turn,
            b.tool_calls_per_turn,
            d.tool_calls_per_turn,
            &count,
            &dec_delta,
            Better::Lower,
        ),
        row(
            "Failure rate",
            a.failure_rate,
            b.failure_rate,
            d.failure_rate,
            &percent,
            &rate_delta,
            Better::Lower,
        ),
    ];
    let has = |f: &CohortFigures| f.calls > 0.0 && !f.mean_prompt_breakdown.is_empty();
    for (key, part, _) in PROMPT_PARTS {
        let av = has(a).then(|| a.mean_prompt_breakdown.get(key).copied().unwrap_or(0.0));
        let bv = has(b).then(|| b.mean_prompt_breakdown.get(key).copied().unwrap_or(0.0));
        let dv = match (av, bv) {
            (Some(x), Some(y)) => Some(
                d.mean_prompt_breakdown
                    .get(key)
                    .copied()
                    .flatten()
                    .unwrap_or(y - x),
            ),
            _ => None,
        };
        rows.push(row(
            &format!("{part} / call"),
            av,
            bv,
            dv,
            &count,
            &tokens_delta,
            Better::Lower,
        ));
    }
    rows
}

pub fn rollup_note(through: Option<&str>) -> Option<String> {
    through.map(|t| format!("Days through {t} use daily rollups; latency is approximate."))
}

// ---------- Bottlenecks ----------

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptPartItem {
    pub part: String,
    pub tokens: f64,
    pub share: Option<f64>,
    pub within: Option<String>,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolBottleneck {
    pub name: String,
    pub calls: f64,
    pub result_tokens: f64,
    pub mean_result_tokens: f64,
    pub carried_tokens: f64,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillBottleneck {
    pub name: String,
    pub index_entry_tokens: f64,
    pub index_tokens: f64,
    pub reads: f64,
    pub read_tokens: f64,
    pub mean_turn_tokens_with_read: Option<f64>,
    pub mean_turn_tokens_without_read: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Skills {
    pub note: String,
    pub items: Vec<SkillBottleneck>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CacheBreak {
    pub conversation_id: String,
    pub bot_id: Option<String>,
    pub breaks: f64,
    pub cache_write_tokens_after: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoopItem {
    pub trace_id: String,
    pub conversation_id: Option<String>,
    pub bot_id: Option<String>,
    pub llm_calls: f64,
    pub tool_calls: f64,
    pub total_tokens: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BottlenecksResponse {
    pub prompt_parts: Vec<PromptPartItem>,
    pub tools: Vec<ToolBottleneck>,
    pub skills: Skills,
    pub cache_breaks: Vec<CacheBreak>,
    pub loops: Vec<LoopItem>,
}

pub const NOTHING_RANKED: &str = "Nothing ranked in this range.";

pub fn bottlenecks_path(from: &str) -> String {
    format!("/api/metrics/bottlenecks?{}", query(&[("from", from)]))
}

/// "abcdefghijkl…" for long ids.
pub fn short_id(id: &str) -> String {
    if id.chars().count() > 14 {
        format!("{}…", id.chars().take(12).collect::<String>())
    } else {
        id.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RankedSection {
    pub title: &'static str,
    pub note: Option<String>,
    /// (title, detail) per row, in the server's order.
    pub rows: Vec<(String, String)>,
    /// The trace each row opens (prompt parts and tools: their first sample; loops: their
    /// own); empty when the section opens none.
    pub traces: Vec<Option<String>>,
}

impl BottlenecksResponse {
    pub fn sections(&self) -> Vec<RankedSection> {
        let parts = self
            .prompt_parts
            .iter()
            .map(|i| {
                let title = match &i.within {
                    Some(w) => format!(
                        "{} (in {})",
                        prompt_part_label(&i.part),
                        prompt_part_label(w)
                    ),
                    None => prompt_part_label(&i.part),
                };
                (
                    title,
                    format!(
                        "{} tokens · {} of prompt",
                        compact(Some(i.tokens)),
                        percent(i.share)
                    ),
                )
            })
            .collect();
        let tools = self
            .tools
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    format!(
                        "{} calls · {} result tokens (mean {}) · {} re-sent later",
                        number(Some(t.calls)),
                        compact(Some(t.result_tokens)),
                        compact(Some(t.mean_result_tokens)),
                        compact(Some(t.carried_tokens))
                    ),
                )
            })
            .collect();
        let skills = self
            .skills
            .items
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    format!(
                        "Index entry {} tokens · {} index tokens across calls · {} reads, {} tokens · mean turn {} with vs {} without",
                        number(Some(s.index_entry_tokens)),
                        compact(Some(s.index_tokens)),
                        number(Some(s.reads)),
                        compact(Some(s.read_tokens)),
                        number(s.mean_turn_tokens_with_read),
                        number(s.mean_turn_tokens_without_read)
                    ),
                )
            })
            .collect();
        let breaks = self
            .cache_breaks
            .iter()
            .map(|c| {
                let agent = c
                    .bot_id
                    .as_deref()
                    .map(|a| format!(" · {a}"))
                    .unwrap_or_default();
                (
                    format!("Conversation {}{agent}", short_id(&c.conversation_id)),
                    format!(
                        "{} prefix changes · {} cache-write tokens after",
                        number(Some(c.breaks)),
                        compact(Some(c.cache_write_tokens_after))
                    ),
                )
            })
            .collect();
        let loops = self
            .loops
            .iter()
            .map(|l| {
                let title = match (&l.conversation_id, &l.bot_id) {
                    (Some(c), _) => format!("Conversation {}", short_id(c)),
                    (None, Some(a)) => format!("Agent {a}"),
                    (None, None) => "Long turn".to_owned(),
                };
                (
                    title,
                    format!(
                        "{} LLM calls · {} tool calls · {} tokens",
                        number(Some(l.llm_calls)),
                        number(Some(l.tool_calls)),
                        compact(Some(l.total_tokens))
                    ),
                )
            })
            .collect();
        let note = Some(self.skills.note.clone()).filter(|n| !n.trim().is_empty());
        vec![
            RankedSection {
                title: "Prompt parts",
                note: None,
                rows: parts,
                traces: self
                    .prompt_parts
                    .iter()
                    .map(|p| p.trace_ids.first().cloned())
                    .collect(),
            },
            RankedSection {
                title: "Tools",
                note: None,
                rows: tools,
                traces: self
                    .tools
                    .iter()
                    .map(|t| t.trace_ids.first().cloned())
                    .collect(),
            },
            RankedSection {
                title: "Skills",
                note,
                rows: skills,
                traces: Vec::new(),
            },
            RankedSection {
                title: "Cache breaks",
                note: None,
                rows: breaks,
                traces: Vec::new(),
            },
            RankedSection {
                title: "Loops",
                note: None,
                rows: loops,
                traces: self
                    .loops
                    .iter()
                    .map(|l| Some(l.trace_id.clone()))
                    .collect(),
            },
        ]
    }
}
