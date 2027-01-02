//! Data model and formatting for Settings › Usage, wired directly to `GET /api/metrics`
//! (`TraceMetrics` from `crates/server/src/http/routes/traces.rs`).

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;

pub const UNAVAILABLE: &str = "—";
pub const NO_MEASUREMENTS: &str = "No traces or token usage recorded in this range.";
pub const LOAD_ERROR_TITLE: &str = "Couldn't load usage";
pub const SERVER_NOT_READY: &str = "The server is not ready yet. Try again in a moment.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MetricsRange {
    Day,
    #[default]
    Week,
    Month,
    All,
}

impl MetricsRange {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::All];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::All => "All",
        }
    }

    pub fn cache_key(self) -> &'static str {
        match self {
            Self::Day => "trace:24h",
            Self::Week => "trace:7d",
            Self::Month => "trace:30d",
            Self::All => "trace:all",
        }
    }

    pub fn since(self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::Day => Some(now - Duration::hours(24)),
            Self::Week => Some(now - Duration::days(7)),
            Self::Month => Some(now - Duration::days(30)),
            Self::All => None,
        }
    }
}

/// Builds the live `/api/metrics` query path matching `MetricsQuery { from }`.
pub fn metrics_path(range: MetricsRange, now: DateTime<Utc>) -> String {
    match range.since(now) {
        Some(from) => format!(
            "/api/metrics?from={}",
            crate::client::ApiClient::path_segment(&from.to_rfc3339())
        ),
        None => "/api/metrics".to_owned(),
    }
}

/// Aggregated token usage, cache hit rate, latency, and breakdown returned by `GET /api/metrics`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraceMetrics {
    pub traces: u64,
    pub failed_traces: u64,
    pub llm_calls: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
    pub avg_duration_ms: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
    pub by_bot: Vec<BotMetrics>,
    pub by_model: Vec<ModelMetrics>,
    pub by_kind: Vec<KindMetrics>,
}

impl TraceMetrics {
    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens.saturating_add(self.completion_tokens)
    }

    pub fn is_empty(&self) -> bool {
        self.traces == 0 && self.llm_calls == 0 && self.total_tokens() == 0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BotMetrics {
    pub bot_id: String,
    pub traces: u64,
    pub failed_traces: u64,
    pub llm_calls: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
}

impl BotMetrics {
    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens.saturating_add(self.completion_tokens)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelMetrics {
    pub provider: String,
    pub model: String,
    pub llm_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
    pub avg_duration_ms: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
}

impl ModelMetrics {
    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens.saturating_add(self.completion_tokens)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KindMetrics {
    pub kind: String,
    pub traces: u64,
    pub failed_traces: u64,
    pub avg_duration_ms: Option<f64>,
}

/// Keeps the last loaded data on screen while refreshing or when a reload fails.
#[derive(Debug, Clone)]
pub(crate) struct Slot<T> {
    pub data: Option<T>,
    pub loading: bool,
    pub error: Option<String>,
    pub generation: u64,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            data: None,
            loading: false,
            error: None,
            generation: 0,
        }
    }
}

impl<T> Slot<T> {
    pub fn start(&mut self) -> u64 {
        self.generation += 1;
        self.loading = true;
        self.generation
    }

    pub fn finish(&mut self, generation: u64, result: Result<T, String>) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(data) => {
                self.data = Some(data);
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
    }
}

pub type LoadState = Slot<TraceMetrics>;

fn grouped(whole: u64) -> String {
    let digits = whole.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1,234.5": at most one decimal, thousands grouped.
pub fn number(value: Option<f64>) -> String {
    let Some(v) = value.filter(|v| v.is_finite()) else {
        return UNAVAILABLE.to_owned();
    };
    let tenths = (v.abs() * 10.0).round() as u64;
    let sign = if v < 0.0 && tenths > 0 { "-" } else { "" };
    let (whole, frac) = (tenths / 10, tenths % 10);
    if frac == 0 {
        format!("{sign}{}", grouped(whole))
    } else {
        format!("{sign}{}.{frac}", grouped(whole))
    }
}

/// "12.3K", "4.5M": compact token/call notation.
pub fn compact(value: u64) -> String {
    let v = value as f64;
    let units = [(1.0, ""), (1e3, "K"), (1e6, "M"), (1e9, "B"), (1e12, "T")];
    let mut i = units.iter().rposition(|(size, _)| v >= *size).unwrap_or(0);
    while i + 1 < units.len() && (v / units[i].0 * 10.0).round() / 10.0 >= 1000.0 {
        i += 1;
    }
    let (size, suffix) = units[i];
    format!("{}{suffix}", number(Some(v / size)))
}

pub fn percent(value: Option<f64>) -> String {
    match value.filter(|v| v.is_finite()) {
        Some(v) => format!("{}%", number(Some(v * 100.0))),
        None => UNAVAILABLE.to_owned(),
    }
}

/// "850 ms" or "1.2 s".
pub fn duration(value: Option<f64>) -> String {
    match value.filter(|v| v.is_finite()) {
        Some(v) if v >= 1000.0 => format!("{} s", number(Some(v / 1000.0))),
        Some(v) => format!("{} ms", number(Some(v.round()))),
        None => UNAVAILABLE.to_owned(),
    }
}

/// "tool_call" or "failedTraces" -> "Tool Call" / "Failed Traces".
pub fn label(raw: &str) -> String {
    let mut spaced = String::new();
    let mut prev: Option<char> = None;
    for c in raw.chars() {
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            spaced.push(' ');
        }
        spaced.push(if c == '_' { ' ' } else { c });
        prev = Some(c);
    }
    let mut out = String::new();
    let mut start = true;
    for c in spaced.chars() {
        if start && c.is_alphanumeric() {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        start = !c.is_alphanumeric();
    }
    out
}
