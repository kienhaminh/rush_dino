//! Per-turn figures of a cohort of `llm_call` and `tool_call` spans, and the
//! delta between two cohorts.
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{
    retention::percentile,
    rollup::{Counts, Dims, RollupRow},
};

const SAMPLE_TRACES: usize = 20;

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    pub prompt: i64,
    pub completion: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokensPerTurn {
    pub prompt: Option<f64>,
    pub completion: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

/// Rates and per-turn figures are `None` when their denominator is zero.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CohortFigures {
    pub calls: i64,
    pub turns: i64,
    pub tool_calls: i64,
    pub failures: i64,
    pub tokens: Tokens,
    pub cost_micro_usd: i64,
    pub tokens_per_turn: TokensPerTurn,
    pub cache_hit_rate: Option<f64>,
    pub cost_per_turn_micro_usd: Option<f64>,
    pub latency_p50_ms: Option<f64>,
    pub latency_p95_ms: Option<f64>,
    pub llm_iterations_per_turn: Option<f64>,
    pub tool_calls_per_turn: Option<f64>,
    /// Failed spans over `llm_call` plus `tool_call` spans.
    pub failure_rate: Option<f64>,
    pub failure_rate_by_class: BTreeMap<String, f64>,
    /// Mean estimated prompt tokens per `llm_call`, per breakdown part.
    pub mean_prompt_breakdown: BTreeMap<String, f64>,
    /// Up to 20 traces in the cohort still held in detail, newest last.
    pub sample_trace_ids: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CohortDelta {
    pub calls: i64,
    pub turns: i64,
    pub tool_calls: i64,
    pub tokens_per_turn: TokensPerTurn,
    pub cache_hit_rate: Option<f64>,
    pub cost_per_turn_micro_usd: Option<f64>,
    pub latency_p50_ms: Option<f64>,
    pub latency_p95_ms: Option<f64>,
    pub llm_iterations_per_turn: Option<f64>,
    pub tool_calls_per_turn: Option<f64>,
    pub failure_rate: Option<f64>,
    pub failure_rate_by_class: BTreeMap<String, Option<f64>>,
    pub mean_prompt_breakdown: BTreeMap<String, Option<f64>>,
}

fn ratio(numerator: i64, denominator: i64) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

fn diff(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(b? - a?)
}

/// Turn key of a rolled-up row: its dimensions without kind and purpose.
fn turn_group(dims: &Dims) -> Dims {
    Dims {
        kind: String::new(),
        purpose: String::new(),
        ..dims.clone()
    }
}

/// Figures for `rows`. Turns are distinct traces while spans are held in
/// detail; once a day is rolled up, a turn group counts its busiest purpose.
/// Latency percentiles are exact over detailed spans and a call-weighted mean
/// of daily percentiles when any row is rolled up.
pub fn figures<'a>(rows: impl IntoIterator<Item = &'a RollupRow>) -> CohortFigures {
    let mut out = CohortFigures::default();
    let mut traces: BTreeSet<String> = BTreeSet::new();
    let mut rolled_turns: BTreeMap<Dims, i64> = BTreeMap::new();
    let mut failures_by_class = Counts::new();
    let mut breakdown = Counts::new();
    let mut samples: Vec<i64> = Vec::new();
    let mut weighted = [0f64; 2];
    let mut weights = [0i64; 2];
    let mut any_rolled = false;
    for row in rows {
        let totals = &row.totals;
        out.failures += totals.failure_count;
        for (class, count) in &totals.failures_by_class {
            *failures_by_class.entry(class.clone()).or_default() += count;
        }
        if row.dims.kind == "tool_call" {
            out.tool_calls += totals.call_count;
            continue;
        }
        out.calls += totals.call_count;
        out.tokens.prompt += totals.prompt_tokens;
        out.tokens.completion += totals.completion_tokens;
        out.tokens.cache_read += totals.cache_read_tokens;
        out.tokens.cache_write += totals.cache_write_tokens;
        out.cost_micro_usd += totals.cost_micro_usd;
        for (part, tokens) in &totals.prompt_breakdown {
            *breakdown.entry(part.clone()).or_default() += tokens;
        }
        match &row.trace_ids {
            Some(ids) => {
                traces.extend(ids.iter().cloned());
                samples.extend(&row.latency.samples);
            }
            None => {
                any_rolled = true;
                let turns = rolled_turns.entry(turn_group(&row.dims)).or_default();
                *turns = (*turns).max(totals.turn_count);
            }
        }
        for (index, value) in [row.latency.p50_ms, row.latency.p95_ms]
            .into_iter()
            .enumerate()
        {
            if let Some(value) = value {
                weighted[index] += value as f64 * totals.call_count as f64;
                weights[index] += totals.call_count;
            }
        }
    }
    out.turns = traces.len() as i64 + rolled_turns.values().sum::<i64>();
    out.sample_trace_ids = traces.into_iter().rev().take(SAMPLE_TRACES).collect();
    out.sample_trace_ids.reverse();

    let per_turn = |value: i64| ratio(value, out.turns);
    out.tokens_per_turn = TokensPerTurn {
        prompt: per_turn(out.tokens.prompt),
        completion: per_turn(out.tokens.completion),
        cache_read: per_turn(out.tokens.cache_read),
        cache_write: per_turn(out.tokens.cache_write),
    };
    out.cache_hit_rate = ratio(out.tokens.cache_read, out.tokens.prompt);
    out.cost_per_turn_micro_usd = per_turn(out.cost_micro_usd);
    out.llm_iterations_per_turn = per_turn(out.calls);
    out.tool_calls_per_turn = per_turn(out.tool_calls);
    let spans = out.calls + out.tool_calls;
    out.failure_rate = ratio(out.failures, spans);
    out.failure_rate_by_class = failures_by_class
        .into_iter()
        .filter_map(|(class, count)| Some((class, ratio(count, spans)?)))
        .collect();
    out.mean_prompt_breakdown = breakdown
        .into_iter()
        .filter_map(|(part, tokens)| Some((part, ratio(tokens, out.calls)?)))
        .collect();
    if any_rolled {
        out.latency_p50_ms = (weights[0] > 0).then(|| weighted[0] / weights[0] as f64);
        out.latency_p95_ms = (weights[1] > 0).then(|| weighted[1] / weights[1] as f64);
    } else {
        samples.sort_unstable();
        out.latency_p50_ms = percentile(&samples, 50).map(|v| v as f64);
        out.latency_p95_ms = percentile(&samples, 95).map(|v| v as f64);
    }
    out
}

/// Per-key `b` minus `a`; a key missing on a side with spans counts as zero.
fn diff_rates(
    a: &CohortFigures,
    b: &CohortFigures,
    pick: fn(&CohortFigures) -> &BTreeMap<String, f64>,
    denominator: fn(&CohortFigures) -> i64,
) -> BTreeMap<String, Option<f64>> {
    let side = |figures: &CohortFigures, key: &str| {
        pick(figures)
            .get(key)
            .copied()
            .or((denominator(figures) > 0).then_some(0.0))
    };
    pick(a)
        .keys()
        .chain(pick(b).keys())
        .map(|key| (key.clone(), diff(side(a, key), side(b, key))))
        .collect()
}

/// `b` minus `a`; `None` where either side has no value.
pub fn delta(a: &CohortFigures, b: &CohortFigures) -> CohortDelta {
    CohortDelta {
        calls: b.calls - a.calls,
        turns: b.turns - a.turns,
        tool_calls: b.tool_calls - a.tool_calls,
        tokens_per_turn: TokensPerTurn {
            prompt: diff(a.tokens_per_turn.prompt, b.tokens_per_turn.prompt),
            completion: diff(a.tokens_per_turn.completion, b.tokens_per_turn.completion),
            cache_read: diff(a.tokens_per_turn.cache_read, b.tokens_per_turn.cache_read),
            cache_write: diff(a.tokens_per_turn.cache_write, b.tokens_per_turn.cache_write),
        },
        cache_hit_rate: diff(a.cache_hit_rate, b.cache_hit_rate),
        cost_per_turn_micro_usd: diff(a.cost_per_turn_micro_usd, b.cost_per_turn_micro_usd),
        latency_p50_ms: diff(a.latency_p50_ms, b.latency_p50_ms),
        latency_p95_ms: diff(a.latency_p95_ms, b.latency_p95_ms),
        llm_iterations_per_turn: diff(a.llm_iterations_per_turn, b.llm_iterations_per_turn),
        tool_calls_per_turn: diff(a.tool_calls_per_turn, b.tool_calls_per_turn),
        failure_rate: diff(a.failure_rate, b.failure_rate),
        failure_rate_by_class: diff_rates(
            a,
            b,
            |f| &f.failure_rate_by_class,
            |f| f.calls + f.tool_calls,
        ),
        mean_prompt_breakdown: diff_rates(a, b, |f| &f.mean_prompt_breakdown, |f| f.calls),
    }
}
