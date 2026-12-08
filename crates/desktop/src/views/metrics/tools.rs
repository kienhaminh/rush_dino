//! Rules of the Developer-mode Metrics **Tools** tab (web `ToolActivityCharts`,
//! `ToolOptimizationCharts`): recorded tool outcomes over time, by day and hour, and
//! which tools fail, run slow or score poorly.

use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone};
use serde::Deserialize;

use super::model::{MetricsRange, compact, duration, number, percent};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcomes {
    pub succeeded: f64,
    pub failed: f64,
    pub blocked: f64,
    pub running: f64,
}

impl Outcomes {
    pub fn total(&self) -> f64 {
        self.succeeded + self.failed + self.blocked + self.running
    }

    fn add(&mut self, o: &Outcomes) {
        self.succeeded += o.succeeded;
        self.failed += o.failed;
        self.blocked += o.blocked;
        self.running += o.running;
    }

    /// Succeeded, Failed, Blocked, Running, in stack order.
    pub fn values(&self) -> [f64; 4] {
        [self.succeeded, self.failed, self.blocked, self.running]
    }
}

pub const OUTCOME_NAMES: [&str; 4] = ["Succeeded", "Failed", "Blocked", "Running"];

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityBucket {
    pub bucket: String,
    #[serde(flatten)]
    pub counts: Outcomes,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityHour {
    pub date: String,
    pub hour: u32,
    #[serde(flatten)]
    pub counts: Outcomes,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolActivity {
    pub timeline: Vec<ActivityBucket>,
    pub hours: Vec<ActivityHour>,
    pub first_recorded_at: Option<String>,
    pub until: String,
    pub tools: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QualityBucket {
    pub bucket: String,
    pub judged: f64,
    pub irrelevant: f64,
    pub argument_mismatch: f64,
    pub unhelpful: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OptimizationTool {
    pub name: String,
    pub calls: f64,
    #[serde(flatten)]
    pub counts: Outcomes,
    pub timed_calls: f64,
    pub p95_duration_ms: Option<f64>,
    pub total_duration_ms: Option<f64>,
    pub quality: Vec<QualityBucket>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ToolOptimization {
    pub tools: Vec<OptimizationTool>,
}

pub const ACTIVITY_UNAVAILABLE: &str = "Tool activity is unavailable.";
pub const ACTIVITY_LOAD_ERROR: &str = "Could not load tool activity.";
pub const OPTIMIZATION_UNAVAILABLE: &str = "Tool optimization unavailable.";
pub const NO_MATCH: &str = "No tools match these filters.";
pub const NO_TIMING: &str = "Execution timing unavailable.";
pub const NO_ACTIVITY: &str = "No measured activity in this range.";
pub const EFFICIENCY_NOTE: &str = "Bubble size reflects total duration; color shows failure rate.";
pub const QUALITY_NOTE: &str = "Share of assessed calls flagged for quality issues.";

/// "UTC+07:00" for minutes east of UTC.
pub fn zone_label(tz_offset_minutes: i32) -> String {
    let sign = if tz_offset_minutes < 0 { '-' } else { '+' };
    let m = tz_offset_minutes.abs();
    format!("UTC{sign}{:02}:{:02}", m / 60, m % 60)
}

pub fn activity_subtitle(tz_offset_minutes: i32) -> String {
    format!(
        "Recorded execution outcomes, grouped by call start time. Local time · {}. These are execution results, not quality estimates.",
        zone_label(tz_offset_minutes)
    )
}

/// The tool picker: "All tools" (empty) first, then every recorded tool and the chosen one.
pub fn tool_options(tools: &[String], chosen: &str) -> Vec<String> {
    let mut list: Vec<String> = tools
        .iter()
        .cloned()
        .chain((!chosen.is_empty()).then(|| chosen.to_owned()))
        .collect();
    list.sort();
    list.dedup();
    list
}

/// Recorded calls, success rate of finished calls, failed, blocked.
pub fn activity_kpis(activity: &ToolActivity) -> [(String, &'static str); 4] {
    let mut sum = Outcomes::default();
    for b in &activity.timeline {
        sum.add(&b.counts);
    }
    let calls = sum.total();
    let completed = calls - sum.running;
    [
        (compact(Some(calls)), "Recorded calls"),
        (
            percent((completed > 0.0).then(|| sum.succeeded / completed)),
            "Success rate · finished calls",
        ),
        (number(Some(sum.failed)), "Failed"),
        (number(Some(sum.blocked)), "Blocked"),
    ]
}

pub fn no_calls_line(tool: &str) -> String {
    if tool.is_empty() {
        "No recorded tool calls in this range.".to_owned()
    } else {
        format!("No recorded tool calls in this range for {tool}.")
    }
}

/// "11-30 14:00" for the 24 h range, "11-30" otherwise.
pub fn activity_label(bucket: &str, range: MetricsRange) -> String {
    let day = bucket.get(5..10).unwrap_or(bucket);
    match (range, bucket.get(11..16)) {
        (MetricsRange::Day, Some(time)) => format!("{day} {time}"),
        _ => day.to_owned(),
    }
}

fn zone(tz_offset_minutes: i32) -> FixedOffset {
    FixedOffset::east_opt(tz_offset_minutes * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("utc"))
}

/// A bucket key ("2026-11-30" or "2026-11-30T14:00") as local time.
pub fn bucket_start(bucket: &str, tz_offset_minutes: i32) -> Option<DateTime<FixedOffset>> {
    let naive = NaiveDateTime::parse_from_str(bucket, "%Y-%m-%dT%H:%M")
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(bucket, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })?;
    zone(tz_offset_minutes).from_local_datetime(&naive).single()
}

fn instant(raw: Option<&str>) -> Option<DateTime<FixedOffset>> {
    raw.and_then(|r| DateTime::parse_from_rfc3339(r).ok())
}

/// A bucket counts only if recording had started before it ended; earlier ones are blank,
/// not zero.
pub fn bucket_covered(
    bucket: &str,
    range: MetricsRange,
    first_recorded_at: Option<&str>,
    tz: i32,
) -> bool {
    let (Some(start), Some(first)) = (bucket_start(bucket, tz), instant(first_recorded_at)) else {
        return false;
    };
    let len = if range == MetricsRange::Day {
        Duration::hours(1)
    } else {
        Duration::days(1)
    };
    start + len > first
}

/// Heatmap rows: the distinct days of the timeline, in order.
pub fn heatmap_dates(activity: &ToolActivity) -> Vec<String> {
    let mut dates: Vec<String> = Vec::new();
    for b in &activity.timeline {
        let d = b.bucket.get(..10).unwrap_or(&b.bucket).to_owned();
        if dates.last() != Some(&d) && !dates.contains(&d) {
            dates.push(d);
        }
    }
    dates
}

pub fn heatmap_cell(activity: &ToolActivity, date: &str, hour: u32) -> Outcomes {
    activity
        .hours
        .iter()
        .find(|h| h.date == date && h.hour == hour)
        .map(|h| h.counts.clone())
        .unwrap_or_default()
}

/// A cell has coverage when it lies inside the window and recording had started.
pub fn cell_available(activity: &ToolActivity, date: &str, hour: u32, tz: i32) -> bool {
    let Some(first) = instant(activity.first_recorded_at.as_deref()) else {
        return false;
    };
    let Some(cell) = bucket_start(&format!("{date}T{hour:02}:00"), tz) else {
        return false;
    };
    let until = instant(Some(&activity.until));
    let window_start = activity
        .timeline
        .first()
        .and_then(|b| bucket_start(&b.bucket, tz))
        .or(until);
    window_start.is_some_and(|w| cell >= w)
        && until.is_some_and(|u| cell <= u)
        && cell + Duration::hours(1) > first
}

/// Shade 0.2–1.0 by log count against the busiest cell.
pub fn intensity(count: f64, max: f64) -> f32 {
    let max = max.max(1.0);
    (0.2 + 0.8 * (1.0 + count).ln() / (1.0 + max).ln()) as f32
}

pub fn cell_card(date: &str, hour: u32, counts: &Outcomes, available: bool) -> String {
    let head = format!("{date} · {hour:02}:00");
    if !available {
        return format!("{head}\nNo coverage");
    }
    let mut lines = vec![
        head,
        format!("{} recorded calls", number(Some(counts.total()))),
    ];
    for (name, v) in OUTCOME_NAMES.iter().zip(counts.values()) {
        lines.push(format!("{name} {}", number(Some(v))));
    }
    lines.join("\n")
}

// ---------- Optimization ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolGroup {
    #[default]
    All,
    Errors,
    Slow,
    Rare,
}

impl ToolGroup {
    pub const ALL: [Self; 4] = [Self::All, Self::Errors, Self::Slow, Self::Rare];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All tools",
            Self::Errors => "Error-prone · ≥20% failed",
            Self::Slow => "Slow · p95 ≥10s",
            Self::Rare => "Rarely used · ≤10 calls",
        }
    }
}

pub const MIN_CALLS: [(f64, &str); 3] = [
    (1.0, "Min. 1 call"),
    (5.0, "Min. 5 calls"),
    (20.0, "Min. 20 calls"),
];

/// failed / (succeeded + failed), or none without finished calls.
pub fn error_rate(t: &OptimizationTool) -> Option<f64> {
    let finished = t.counts.failed + t.counts.succeeded;
    (finished > 0.0).then(|| t.counts.failed / finished)
}

pub fn filter_tools(
    tools: &[OptimizationTool],
    group: ToolGroup,
    min_calls: f64,
) -> Vec<&OptimizationTool> {
    tools
        .iter()
        .filter(|t| t.calls >= min_calls)
        .filter(|t| match group {
            ToolGroup::All => true,
            ToolGroup::Errors => error_rate(t).unwrap_or(0.0) >= 0.2,
            ToolGroup::Slow => t.p95_duration_ms.is_some_and(|p| p >= 10_000.0),
            ToolGroup::Rare => t.calls <= 10.0,
        })
        .collect()
}

/// Colour step for a bubble: 0 muted (no rate), 2 under 5%, 3 under 20%, 5 at or above.
pub fn rate_tone(rate: Option<f64>) -> usize {
    match rate {
        None => 0,
        Some(r) if r >= 0.2 => 5,
        Some(r) if r >= 0.05 => 3,
        Some(_) => 2,
    }
}

/// Bubble chart scales over all tools (before filtering), as on the web.
#[derive(Debug, Clone, PartialEq)]
pub struct BubbleScale {
    pub max_calls: f64,
    pub y_max_s: f64,
    pub max_total_ms: f64,
}

impl BubbleScale {
    pub fn new(all: &[OptimizationTool]) -> Self {
        let max_calls = all.iter().map(|t| t.calls).fold(2.0_f64, f64::max) * 1.4;
        let highest = all
            .iter()
            .filter_map(|t| t.p95_duration_ms)
            .map(|p| p / 1000.0)
            .fold(1.0_f64, f64::max);
        let magnitude = 10f64.powf(highest.log10().floor());
        let y_max_s = (highest * 1.1 / magnitude).ceil() * magnitude;
        let max_total_ms = all
            .iter()
            .map(|t| t.total_duration_ms.unwrap_or(0.0))
            .fold(1.0_f64, f64::max);
        Self {
            max_calls,
            y_max_s,
            max_total_ms,
        }
    }

    /// 0–1 across the log-scaled call axis.
    pub fn x(&self, calls: f64) -> f32 {
        ((calls.max(1.0).ln()) / self.max_calls.ln()).clamp(0.0, 1.0) as f32
    }

    pub fn y(&self, p95_ms: f64) -> f32 {
        (p95_ms / 1000.0 / self.y_max_s).clamp(0.0, 1.0) as f32
    }

    /// Area ∝ total time, up to a 17 px radius, at least 3 px.
    pub fn radius(&self, total_ms: Option<f64>) -> f32 {
        let share = total_ms.unwrap_or(0.0) / self.max_total_ms;
        (17.0 * share.max(0.0).sqrt()).max(3.0) as f32
    }

    /// 1, 5, 10, 50 … up to the axis end.
    pub fn x_ticks(&self) -> Vec<f64> {
        let mut ticks = Vec::new();
        let mut base = 1.0;
        while base <= self.max_calls {
            ticks.push(base);
            if base * 5.0 <= self.max_calls {
                ticks.push(base * 5.0);
            }
            base *= 10.0;
        }
        ticks
    }
}

pub fn bubble_card(t: &OptimizationTool) -> String {
    format!(
        "{}\nCalls {}\nFailed {} ({})\np95 {}\nTotal time {}\nTimed calls {}/{}",
        t.name,
        number(Some(t.calls)),
        number(Some(t.counts.failed)),
        percent(error_rate(t)),
        duration(t.p95_duration_ms),
        duration(t.total_duration_ms),
        number(Some(t.timed_calls)),
        number(Some(t.calls))
    )
}

pub fn selected_line(t: &OptimizationTool) -> String {
    format!(
        "{} · {} calls · {} failed ({}) · p95 {} · Total {} · {}/{} timed",
        t.name,
        number(Some(t.calls)),
        number(Some(t.counts.failed)),
        percent(error_rate(t)),
        duration(t.p95_duration_ms),
        duration(t.total_duration_ms),
        number(Some(t.timed_calls)),
        number(Some(t.calls))
    )
}

pub const QUALITY_SERIES: [&str; 3] =
    ["Unrelated tool", "Mismatched arguments", "Unhelpful result"];

/// Per bucket, the three warning rates (percent of assessed calls), `None` when nothing was
/// assessed; plus the "{judged}/{calls} assessed" line.
pub fn quality(tools: &[&OptimizationTool], buckets: &[String]) -> (Vec<[Option<f64>; 3]>, String) {
    let mut judged_total = 0.0;
    let rows = buckets
        .iter()
        .map(|bucket| {
            let (mut judged, mut flags) = (0.0, [0.0; 3]);
            for q in tools
                .iter()
                .flat_map(|t| t.quality.iter())
                .filter(|q| &q.bucket == bucket)
            {
                judged += q.judged;
                flags[0] += q.irrelevant;
                flags[1] += q.argument_mismatch;
                flags[2] += q.unhelpful;
            }
            judged_total += judged;
            flags.map(|f| (judged > 0.0).then(|| f / judged * 100.0))
        })
        .collect();
    let calls: f64 = tools.iter().map(|t| t.calls).sum();
    let mut line = format!(
        "{}/{} assessed",
        number(Some(judged_total)),
        number(Some(calls))
    );
    if calls > 0.0 {
        line.push_str(&format!(" · {}", percent(Some(judged_total / calls))));
    }
    (rows, line)
}

/// "11-30 14:00" when the key has a time, else the key from its month on.
pub fn quality_label(bucket: &str) -> String {
    if bucket.contains('T') {
        format!(
            "{} {}",
            bucket.get(5..10).unwrap_or(bucket),
            bucket.get(11..16).unwrap_or("")
        )
    } else {
        bucket.get(5..).unwrap_or(bucket).to_owned()
    }
}
