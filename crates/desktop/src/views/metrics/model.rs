//! Rules of the Metrics Overview (web `MetricsOverview` and `format.ts`): the response
//! shape, how each figure is written and which sections show. A value the server did not
//! send is `None` and reads "—", never zero.

use serde::Deserialize;

/// What a missing or unmeasured figure reads.
pub const UNAVAILABLE: &str = "—";
pub const PRICE_UNAVAILABLE: &str = "Price unavailable";
pub const NO_SERIES: &str = "Summary available; no time series to show.";
pub const NO_MEASUREMENTS: &str = "No token or latency measurements in this range.";
pub const LOAD_ERROR_TITLE: &str = "Unable to load usage";
pub const SERVER_NOT_READY: &str = "The server is not ready yet. Try again in a moment.";
const TOP_MODELS: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MetricsRange {
    Day,
    #[default]
    Week,
    Month,
}

impl MetricsRange {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }
}

/// The route for one range. The offset is minutes east of UTC, as the web sends it.
pub fn metrics_path(range: MetricsRange, tz_offset_minutes: i32) -> String {
    format!(
        "/api/metrics?range={}&tzOffsetMinutes={tz_offset_minutes}",
        range.as_str()
    )
}

/// Minutes east of UTC from chrono's `local_minus_utc` seconds.
pub fn tz_offset_minutes(local_minus_utc_secs: i32) -> i32 {
    local_minus_utc_secs / 60
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Totals {
    pub conversations: Option<f64>,
    pub messages: Option<f64>,
    pub llm_calls: Option<f64>,
    pub prompt_tokens: Option<f64>,
    pub completion_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub total_tokens: Option<f64>,
    pub estimated_cost_usd: Option<f64>,
    pub service_cost_usd: Option<f64>,
    pub unpriced_service_requests: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub runs: Option<f64>,
    pub failed_runs: Option<f64>,
    pub tool_calls: Option<f64>,
    pub tool_errors: Option<f64>,
    pub log_errors: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bucket {
    pub bucket: String,
    pub llm_calls: Option<f64>,
    pub prompt_tokens: Option<f64>,
    pub completion_tokens: Option<f64>,
    pub cache_read_tokens: Option<f64>,
    pub cost_usd: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
    pub avg_latency_ms: Option<f64>,
    pub runs: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelUsage {
    pub provider: String,
    pub model: String,
    pub total_tokens: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServiceUsage {
    pub requests: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LabelCount {
    pub label: String,
    pub count: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CacheUsage {
    pub calls: Option<f64>,
    pub hit_rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotUsage {
    pub agent_id: String,
    pub total_tokens: f64,
    pub turns: Option<u64>,
    pub cost_usd: Option<f64>,
}

impl BotUsage {
    pub fn tokens_per_turn(&self) -> Option<f64> {
        self.turns
            .filter(|&n| n > 0)
            .map(|n| self.total_tokens / n as f64)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overview {
    pub bucket_unit: String,
    pub since: String,
    pub totals: Totals,
    pub timeline: Vec<Bucket>,
    pub models: Vec<ModelUsage>,
    pub bots: Vec<BotUsage>,
    pub services: Vec<ServiceUsage>,
    pub run_states: Vec<LabelCount>,
    pub log_levels: Vec<LabelCount>,
    pub cache: CacheUsage,
    pub tool_activity: Option<super::tools::ToolActivity>,
    pub tool_optimization: Option<super::tools::ToolOptimization>,
}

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

/// "12.3K", "4.5M": the web's compact notation.
pub fn compact(value: Option<f64>) -> String {
    let Some(v) = value.filter(|v| v.is_finite()) else {
        return UNAVAILABLE.to_owned();
    };
    let units = [(1.0, ""), (1e3, "K"), (1e6, "M"), (1e9, "B"), (1e12, "T")];
    let mut i = units
        .iter()
        .rposition(|(size, _)| v.abs() >= *size)
        .unwrap_or(0);
    // 999,950 rounds to 1,000K: move up a unit, as the web's compact notation does.
    while i + 1 < units.len() && (v.abs() / units[i].0 * 10.0).round() / 10.0 >= 1000.0 {
        i += 1;
    }
    let (size, suffix) = units[i];
    format!("{}{suffix}", number(Some(v / size)))
}

/// "$1.23"; under a dollar up to four decimals, never fewer than two.
pub fn money(value: Option<f64>) -> String {
    let Some(v) = value.filter(|v| v.is_finite()) else {
        return UNAVAILABLE.to_owned();
    };
    let digits = if v > 0.0 && v < 1.0 { 4 } else { 2 };
    let fixed = format!("{:.*}", digits, v.abs());
    let (whole, frac) = fixed.split_once('.').unwrap_or((&fixed, ""));
    // At least two decimals, up to four under a dollar: $0.50, $0.0123.
    let mut frac = frac.trim_end_matches('0').to_owned();
    while frac.len() < 2 {
        frac.push('0');
    }
    let whole = grouped(whole.parse().unwrap_or(0));
    let sign = if v < 0.0 { "-" } else { "" };
    format!("{sign}${whole}.{frac}")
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

/// "failed_runs" or "failedRuns" → "Failed Runs".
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

/// A cost total that says when some or all of its requests had no price.
pub fn priced_cost(
    usd: Option<f64>,
    unpriced: Option<f64>,
    requests: f64,
) -> (String, Option<String>) {
    let unpriced_count = unpriced.unwrap_or(0.0);
    let value = if requests > 0.0 && unpriced_count >= requests {
        PRICE_UNAVAILABLE.to_owned()
    } else {
        money(usd)
    };
    let note = (unpriced_count > 0.0).then(|| format!("{} unpriced", number(Some(unpriced_count))));
    (value, note)
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Kpi {
    pub name: &'static str,
    pub value: String,
    pub detail: Option<String>,
    /// Sparkline values; empty when nothing above zero.
    pub values: Vec<f64>,
    /// Chart colour 1–4, as on the web.
    pub index: usize,
}

fn spark(values: Vec<f64>) -> Vec<f64> {
    if values.iter().any(|v| *v > 0.0) {
        values
    } else {
        Vec::new()
    }
}

impl Overview {
    /// The four headline figures, each with its sparkline.
    pub fn kpis(&self) -> Vec<Kpi> {
        let t = &self.totals;
        let requests: f64 = self.services.iter().map(|s| s.requests).sum();
        let (_, unpriced_note) =
            priced_cost(t.service_cost_usd, t.unpriced_service_requests, requests);
        let has_cache_calls = self.cache.calls.is_some_and(|c| c > 0.0);
        let series = |f: &dyn Fn(&Bucket) -> Option<f64>| {
            spark(self.timeline.iter().map(|b| f(b).unwrap_or(0.0)).collect())
        };
        vec![
            Kpi {
                name: "Tokens",
                value: compact(t.total_tokens),
                detail: Some(format!(
                    "{} in · {} out",
                    compact(t.prompt_tokens),
                    compact(t.completion_tokens)
                )),
                values: series(&|b| sum(b.prompt_tokens, b.completion_tokens)),
                index: 1,
            },
            Kpi {
                name: "Est. cost",
                value: money(t.estimated_cost_usd),
                detail: Some(match unpriced_note {
                    Some(note) => format!("LLM + tools · {note} tool requests"),
                    None => "LLM + tools".to_owned(),
                }),
                values: series(&|b| b.cost_usd),
                index: 2,
            },
            Kpi {
                name: "LLM calls",
                value: number(t.llm_calls),
                detail: Some(format!(
                    "Cache hit {}",
                    percent(if has_cache_calls {
                        self.cache.hit_rate
                    } else {
                        None
                    })
                )),
                values: series(&|b| b.llm_calls),
                index: 4,
            },
            Kpi {
                name: "Runs",
                value: number(t.runs),
                detail: Some(format!("{} failed", number(t.failed_runs))),
                values: series(&|b| b.runs),
                index: 3,
            },
        ]
    }

    /// A turn belongs to each bot that worked on it. Weight by bot turns, not by bots.
    pub fn plain_kpis(&self) -> Vec<Kpi> {
        let t = &self.totals;
        let turns = self
            .bots
            .iter()
            .try_fold(0_u64, |sum, b| sum.checked_add(b.turns?));
        let bot_tokens: f64 = self.bots.iter().map(|b| b.total_tokens).sum();
        let avg = turns.filter(|&n| n > 0).map(|n| bot_tokens / n as f64);
        let count = self.bots.iter().filter(|b| !b.agent_id.is_empty()).count();
        let incomplete = self.bots.iter().any(|b| b.cost_usd.is_none())
            || t.unpriced_service_requests.unwrap_or_default() > 0.0;
        let cost = t.estimated_cost_usd.filter(|&v| v > 0.0 || !incomplete);
        let figure = |name, value, detail| Kpi {
            name,
            value,
            detail,
            values: Vec::new(),
            index: 1,
        };
        vec![
            figure(
                "Total tokens",
                compact(t.total_tokens),
                match count {
                    0 => None,
                    1 => Some("1 active bot".into()),
                    _ => Some(format!("{count} active bots")),
                },
            ),
            figure(
                "Tokens / turn",
                compact(avg),
                match turns {
                    Some(0) => None,
                    Some(1) => Some("1 turn".into()),
                    Some(n) => Some(format!("{} turns", grouped(n))),
                    None => Some("Turn count unavailable".into()),
                },
            ),
            figure(
                "Est. cost",
                money(cost),
                Some(
                    if incomplete && t.service_cost_usd.unwrap_or_default() > 0.0 {
                        "Includes tools · partial"
                    } else if incomplete {
                        "Partial pricing"
                    } else if t.service_cost_usd.unwrap_or_default() > 0.0 {
                        "Includes tools"
                    } else if cost.is_none() {
                        "Price unavailable"
                    } else {
                        "Model usage"
                    }
                    .to_owned(),
                ),
            ),
        ]
    }

    pub fn by_consumption(&self) -> Vec<&BotUsage> {
        let mut bots: Vec<_> = self.bots.iter().collect();
        bots.sort_by(|a, b| {
            b.total_tokens
                .total_cmp(&a.total_tokens)
                .then_with(|| a.agent_id.cmp(&b.agent_id))
        });
        bots
    }

    /// The smaller figures under the headline row.
    pub fn secondary(&self) -> Vec<(&'static str, String, Option<String>)> {
        let t = &self.totals;
        let tool_errors = match (t.tool_calls, t.tool_errors) {
            (Some(calls), Some(errors)) if calls > 0.0 => {
                Some(format!("{} errors", percent(Some(errors / calls))))
            }
            _ => None,
        };
        vec![
            (
                "Latency",
                duration(t.avg_latency_ms),
                Some(format!("First token {}", duration(t.avg_ttft_ms))),
            ),
            ("Tool calls", number(t.tool_calls), tool_errors),
            (
                "New conversations",
                number(t.conversations),
                Some(format!("{} messages", number(t.messages))),
            ),
            (
                "Log errors",
                number(t.log_errors),
                Some("Server log".to_owned()),
            ),
        ]
    }

    pub fn has_token_timeline(&self) -> bool {
        self.timeline.iter().any(|b| {
            b.prompt_tokens.is_some_and(|v| v > 0.0) || b.completion_tokens.is_some_and(|v| v > 0.0)
        })
    }

    pub fn has_latency_timeline(&self) -> bool {
        self.timeline
            .iter()
            .any(|b| b.avg_latency_ms.is_some() || b.avg_ttft_ms.is_some())
    }

    pub fn has_token_measurements(&self) -> bool {
        self.totals.total_tokens.is_some_and(|v| v > 0.0) || self.has_token_timeline()
    }

    pub fn has_latency_measurements(&self) -> bool {
        self.totals.avg_latency_ms.is_some()
            || self.totals.avg_ttft_ms.is_some()
            || self.has_latency_timeline()
    }

    /// "14:00" for hourly buckets, "11-30" for daily ones.
    pub fn bucket_labels(&self) -> Vec<String> {
        let (from, to) = if self.bucket_unit == "hour" {
            (11, 16)
        } else {
            (5, 10)
        };
        self.timeline
            .iter()
            .map(|b| b.bucket.get(from..to).unwrap_or(&b.bucket).to_owned())
            .collect()
    }

    /// Up to eight models by tokens, each with its share of all model tokens.
    pub fn top_models(&self) -> Vec<(&ModelUsage, Option<f64>)> {
        let total: f64 = self.models.iter().map(|m| m.total_tokens).sum();
        let mut models: Vec<&ModelUsage> = self.models.iter().collect();
        models.sort_by(|a, b| b.total_tokens.total_cmp(&a.total_tokens));
        models
            .into_iter()
            .take(TOP_MODELS)
            .map(|m| (m, (total > 0.0).then(|| m.total_tokens / total)))
            .collect()
    }

    /// "Runs by state" and "Server log levels", without zero rows or empty groups.
    pub fn state_groups(&self) -> Vec<(&'static str, Vec<&LabelCount>)> {
        [
            ("Runs by state", &self.run_states),
            ("Server log levels", &self.log_levels),
        ]
        .into_iter()
        .map(|(title, items)| {
            (
                title,
                items.iter().filter(|i| i.count > 0.0).collect::<Vec<_>>(),
            )
        })
        .filter(|(_, items)| !items.is_empty())
        .collect()
    }
}

/// Token chart stack per bucket: cached input, uncached input, output.
pub fn token_stack(b: &Bucket) -> [f64; 3] {
    let prompt = b.prompt_tokens.unwrap_or(0.0);
    let cached = b.cache_read_tokens.unwrap_or(0.0).min(prompt);
    [
        cached,
        (prompt - cached).max(0.0),
        b.completion_tokens.unwrap_or(0.0),
    ]
}

/// An answer applies only if no newer read started after it.
pub fn read_is_current(sent: u64, now: u64) -> bool {
    sent == now
}

/// A rounded axis top at or above `max` (1, 2 or 5 × 10ⁿ), so tick labels read cleanly.
pub fn nice_max(max: f64) -> f64 {
    if !max.is_finite() || max <= 0.0 {
        return 1.0;
    }
    let step = 10f64.powf(max.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * step)
        .find(|top| *top >= max)
        .unwrap_or(10.0 * step)
}

/// The value one bucket's hover card lists for the token chart.
pub fn token_tooltip(label: &str, b: &Bucket) -> String {
    let [cached, input, output] = token_stack(b);
    format!(
        "{label}\nCached input {}\nInput {}\nOutput {}",
        compact(Some(cached)),
        compact(Some(input)),
        compact(Some(output))
    )
}

/// The latency hover card; an unmeasured value reads "—".
pub fn latency_tooltip(label: &str, b: &Bucket) -> String {
    format!(
        "{label}\nFull response {}\nFirst token {}",
        duration(b.avg_latency_ms),
        duration(b.avg_ttft_ms)
    )
}

/// What the page holds between reads. A range change or refresh keeps the shown figures
/// until the new answer lands; only the latest read may change anything.
pub type LoadState = Slot<Overview>;

#[derive(Debug, Clone, PartialEq)]
pub struct Slot<T> {
    pub data: Option<T>,
    /// First-load failure (no data) or the failed refresh shown above the figures.
    pub error: Option<String>,
    pub loading: bool,
    /// Marked when the panel refreshes on revisit so other cached tabs re-fetch when opened
    /// while keeping their current figures visible.
    pub stale: bool,
    pub generation: u64,
    /// The request the shown data answers (a tab reloads when its request changes).
    pub key: String,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            data: None,
            error: None,
            loading: false,
            stale: false,
            generation: 0,
            key: String::new(),
        }
    }
}

impl<T> Slot<T> {
    /// Starts a read and returns its number.
    /// Whether a tab must send `key`: always when forced (Refresh, range change, Try again);
    /// otherwise for a stale slot, a new request (range, filter, or never loaded). An unchanged
    /// fresh one keeps what is shown, and a failed one waits for Try again.
    pub fn needs(&self, key: &str, force: bool) -> bool {
        force
            || (!self.loading && self.stale)
            || self.key != key
            || !(self.data.is_some() || self.loading || self.error.is_some())
    }

    pub fn start(&mut self) -> u64 {
        self.loading = true;
        self.stale = false;
        self.generation += 1;
        self.generation
    }

    /// Applies an answer if it is the latest read; an older one is dropped.
    pub fn finish(&mut self, sent: u64, result: Result<T, String>) {
        if !read_is_current(sent, self.generation) {
            return;
        }
        self.loading = false;
        match result {
            Ok(data) => {
                self.data = Some(data);
                self.error = None;
            }
            Err(err) => self.error = Some(err),
        }
    }
}
